//! `buildContextMenuTemplate` (electron/ipc/context-menu.ts): which items
//! for which click, their order, labels, enabled states and what each does.

use claudius_context_menu::rules::{
    Command, EditFlags, Entry, Host, Target, build, duckduckgo_search_url, google_search_url,
    is_js_space, js_trim, tidy_separators, to_markdown_quote, truncate_preview,
};

const CHAT: Host = Host { chat: true };
const NO_CHAT: Host = Host { chat: false };

/// The rows as `label` / `-` / `label >[sub, …]`, a disabled one as `(label)`.
fn shape(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| match e {
            Entry::Separator => "-".to_owned(),
            Entry::Item { label, enabled, .. } => {
                if *enabled {
                    label.clone()
                } else {
                    format!("({label})")
                }
            }
            Entry::Submenu { label, items } => format!("{label} >{:?}", shape(items)),
        })
        .collect()
}

fn command<'a>(entries: &'a [Entry], label: &str) -> &'a Command {
    for e in entries {
        match e {
            Entry::Item {
                label: l,
                command: Some(c),
                ..
            } if l == label => return c,
            Entry::Submenu { items, .. } => {
                if let Some(c) = find(items, label) {
                    return c;
                }
            }
            _ => {}
        }
    }
    panic!("no {label} in {:?}", shape(entries))
}

fn find<'a>(entries: &'a [Entry], label: &str) -> Option<&'a Command> {
    entries.iter().find_map(|e| match e {
        Entry::Item {
            label: l,
            command: Some(c),
            ..
        } if l == label => Some(c),
        _ => None,
    })
}

fn editable() -> Target {
    Target {
        is_editable: true,
        ..Target::default()
    }
}

#[test]
fn a_plain_click_has_no_menu_without_reload_and_inspect() {
    // TS: Reload + Inspect Element (the web view's); natively nothing.
    assert!(build(&Target::default(), CHAT).is_empty());
    // A whitespace-only selection is no selection (`trim().length > 0`).
    assert!(build(&Target::selection(" \n\t\u{feff}\u{a0}"), CHAT).is_empty());
}

#[test]
fn a_link_opens_in_the_browser_or_copies_its_raw_address() {
    let href = "https://example.com/a b?x=\"1\"&y=<2>";
    let m = build(&Target::link(href), CHAT);
    assert_eq!(shape(&m), ["Open Link in Browser", "Copy Link Address"]);
    assert_eq!(
        command(&m, "Open Link in Browser"),
        &Command::OpenExternal(href.to_owned())
    );
    // The raw href, not re-encoded.
    assert_eq!(
        command(&m, "Copy Link Address"),
        &Command::CopyText(href.to_owned())
    );
}

#[test]
fn a_link_the_os_must_not_launch_keeps_only_copy_link_address() {
    // U18c4 (`isSafeExternalUrl`): "Open Link in Browser" only for http,
    // https and mailto, whatever the case or the spaces around it.
    for href in [
        "http://e.test",
        "mailto:a@b.test",
        "HTTPS://E.TEST/",
        "  https://e.test",
    ] {
        let m = build(&Target::link(href), CHAT);
        assert_eq!(
            shape(&m),
            ["Open Link in Browser", "Copy Link Address"],
            "{href}"
        );
    }
    for href in [
        "file:///etc/passwd",
        "FILE:///Applications/Calculator.app",
        "javascript:alert(1)",
        " \tjavascript:alert(1)",
        "java\tscript:alert(1)",
        "data:text/html,<b>x</b>",
        "smb://evil.test/share",
        "vscode://file/tmp/a.rs:3",
        "claudius://session/abc",
        "x-apple.systempreferences:com.apple.preference.security",
        "not a url",
        "/relative",
    ] {
        let m = build(&Target::link(href), CHAT);
        assert_eq!(shape(&m), ["Copy Link Address"], "{href}");
        assert_eq!(
            command(&m, "Copy Link Address"),
            &Command::CopyText(href.to_owned())
        );
        // A link that is also a selection keeps the selection's items, and
        // its web searches still go out (https, built by the menu).
        let t = Target {
            link_url: href.to_owned(),
            selection_text: "label".to_owned(),
            ..Target::default()
        };
        let m = build(&t, CHAT);
        assert!(find(&m, "Open Link in Browser").is_none(), "{href}");
        assert_eq!(
            command(&m, "Google"),
            &Command::OpenExternal("https://www.google.com/search?q=label".into())
        );
    }
}

#[test]
fn an_editable_field_has_cut_copy_paste_select_all() {
    let m = build(&editable(), CHAT);
    assert_eq!(shape(&m), ["Cut", "Copy", "Paste", "Select All"]);
    assert_eq!(command(&m, "Cut"), &Command::Cut);
    assert_eq!(command(&m, "Copy"), &Command::Copy);
    assert_eq!(command(&m, "Paste"), &Command::Paste);
    assert_eq!(command(&m, "Select All"), &Command::SelectAll);
}

#[test]
fn edit_flags_disable_only_what_they_forbid() {
    // `editFlags?.canCut !== false`: each flag gates its own item.
    let all = EditFlags {
        can_cut: true,
        can_copy: true,
        can_paste: true,
        can_select_all: true,
    };
    for (i, flags) in [
        EditFlags {
            can_cut: false,
            ..all
        },
        EditFlags {
            can_copy: false,
            ..all
        },
        EditFlags {
            can_paste: false,
            ..all
        },
        EditFlags {
            can_select_all: false,
            ..all
        },
    ]
    .into_iter()
    .enumerate()
    {
        let t = Target {
            edit_flags: Some(flags),
            ..editable()
        };
        let mut want: Vec<String> = ["Cut", "Copy", "Paste", "Select All"]
            .map(str::to_owned)
            .to_vec();
        want[i] = format!("({})", want[i]);
        assert_eq!(shape(&build(&t, CHAT)), want);
    }
    let t = Target {
        edit_flags: Some(all),
        ..editable()
    };
    assert_eq!(
        shape(&build(&t, CHAT)),
        ["Cut", "Copy", "Paste", "Select All"]
    );
}

#[test]
fn a_misspelt_word_puts_up_to_five_suggestions_first() {
    let t = Target {
        misspelled_word: "teh".to_owned(),
        dictionary_suggestions: ["the", "tech", "ten", "tea", "tee", "toe"]
            .map(str::to_owned)
            .to_vec(),
        ..editable()
    };
    let m = build(&t, CHAT);
    assert_eq!(
        shape(&m),
        [
            "the",
            "tech",
            "ten",
            "tea",
            "tee",
            "Add to Dictionary",
            "-",
            "Cut",
            "Copy",
            "Paste",
            "Select All"
        ]
    );
    assert_eq!(
        command(&m, "tech"),
        &Command::ReplaceMisspelling("tech".to_owned())
    );
    assert_eq!(
        command(&m, "Add to Dictionary"),
        &Command::AddToDictionary("teh".to_owned())
    );
}

#[test]
fn a_misspelt_word_without_suggestions_says_so_disabled() {
    let t = Target {
        misspelled_word: "qwzx".to_owned(),
        ..editable()
    };
    let m = build(&t, CHAT);
    assert_eq!(
        shape(&m)[..3],
        ["(No spelling suggestions)", "Add to Dictionary", "-"]
    );
    assert!(matches!(&m[0], Entry::Item { command: None, .. }));
}

#[test]
fn spelling_needs_an_editable_field() {
    let t = Target {
        misspelled_word: "teh".to_owned(),
        dictionary_suggestions: vec!["the".to_owned()],
        selection_text: "teh".to_owned(),
        ..Target::default()
    };
    assert!(!shape(&build(&t, CHAT)).contains(&"the".to_owned()));
}

#[test]
fn selected_text_copies_and_offers_the_power_moves() {
    let sel = "line one\n\nline two";
    let m = build(&Target::selection(sel), CHAT);
    assert_eq!(
        shape(&m),
        [
            "Copy",
            "Select All",
            "-",
            "Start New Chat With \"line one line two\"",
            "Append Selection to Current Chat",
            "Copy as Quoted Markdown",
            "Quick Actions >[\"Explain This\", \"Summarize This\"]",
            "Search Web For Selection >[\"Google\", \"DuckDuckGo\"]",
        ]
    );
    assert_eq!(command(&m, "Copy"), &Command::CopySelection(sel.to_owned()));
    assert_eq!(command(&m, "Select All"), &Command::SelectAllText);
    assert_eq!(
        command(&m, "Start New Chat With \"line one line two\""),
        &Command::StartNewChatWithText(sel.to_owned())
    );
    assert_eq!(
        command(&m, "Append Selection to Current Chat"),
        &Command::AppendToComposer(sel.to_owned())
    );
    assert_eq!(
        command(&m, "Copy as Quoted Markdown"),
        &Command::CopyText("> line one\n>\n> line two".to_owned())
    );
    assert_eq!(
        command(&m, "Explain This"),
        &Command::StartNewChatWithText(format!("Explain this in plain language:\n\n{sel}"))
    );
    assert_eq!(
        command(&m, "Summarize This"),
        &Command::StartNewChatWithText(format!(
            "Summarize this concisely (bullet points if useful):\n\n{sel}"
        ))
    );
    assert_eq!(
        command(&m, "Google"),
        &Command::OpenExternal("https://www.google.com/search?q=line%20one%0A%0Aline%20two".into())
    );
    assert_eq!(
        command(&m, "DuckDuckGo"),
        &Command::OpenExternal("https://duckduckgo.com/?q=line%20one%0A%0Aline%20two".into())
    );
}

#[test]
fn without_the_chat_plumbing_the_chat_moves_stay_out() {
    let m = build(&Target::selection("abc"), NO_CHAT);
    assert_eq!(
        shape(&m),
        [
            "Copy",
            "Select All",
            "-",
            "Copy as Quoted Markdown",
            "Search Web For Selection >[\"Google\", \"DuckDuckGo\"]",
        ]
    );
}

#[test]
fn a_selection_in_a_field_keeps_the_field_s_clipboard() {
    let t = Target {
        selection_text: "abc".to_owned(),
        ..editable()
    };
    let m = build(&t, NO_CHAT);
    assert_eq!(
        shape(&m)[..6],
        [
            "Cut",
            "Copy",
            "Paste",
            "Select All",
            "-",
            "Copy as Quoted Markdown"
        ]
    );
    assert_eq!(command(&m, "Copy"), &Command::Copy);
}

#[test]
fn a_selected_link_has_the_link_then_the_selection() {
    let t = Target {
        link_url: "https://a.b/".to_owned(),
        selection_text: "a.b".to_owned(),
        ..Target::default()
    };
    let m = build(&t, NO_CHAT);
    assert_eq!(
        shape(&m)[..6],
        [
            "Open Link in Browser",
            "Copy Link Address",
            "-",
            "Copy",
            "Select All",
            "-"
        ]
    );
}

#[test]
fn a_link_in_a_field_with_a_misspelling_orders_spelling_link_clipboard() {
    let t = Target {
        link_url: "https://x.y/".to_owned(),
        misspelled_word: "teh".to_owned(),
        dictionary_suggestions: vec!["the".to_owned()],
        ..editable()
    };
    assert_eq!(
        shape(&build(&t, CHAT)),
        [
            "the",
            "Add to Dictionary",
            "-",
            "Open Link in Browser",
            "Copy Link Address",
            "-",
            "Cut",
            "Copy",
            "Paste",
            "Select All"
        ]
    );
}

#[test]
fn separators_never_lead_trail_or_double() {
    for t in [
        Target::link("https://a/"),
        Target::selection("x"),
        editable(),
        Target {
            misspelled_word: "w".to_owned(),
            ..editable()
        },
    ] {
        let s = shape(&build(&t, CHAT));
        assert_ne!(s.first().map(String::as_str), Some("-"), "{s:?}");
        assert_ne!(s.last().map(String::as_str), Some("-"), "{s:?}");
        assert!(!s.windows(2).any(|w| w[0] == "-" && w[1] == "-"), "{s:?}");
    }
}

#[test]
fn to_markdown_quote_matches_the_ts() {
    assert_eq!(to_markdown_quote("a"), "> a");
    assert_eq!(to_markdown_quote("a\nb"), "> a\n> b");
    assert_eq!(to_markdown_quote("a\r\nb"), "> a\n> b");
    assert_eq!(to_markdown_quote("a\n\nb"), "> a\n>\n> b");
    assert_eq!(to_markdown_quote(""), ">");
    assert_eq!(to_markdown_quote("a\n"), "> a\n>");
    // A lone `\r` isn't a line break for `/\r?\n/`.
    assert_eq!(to_markdown_quote("a\rb"), "> a\rb");
    // Leading spaces stay.
    assert_eq!(to_markdown_quote("  x"), ">   x");
}

#[test]
fn truncate_preview_flattens_and_cuts_at_thirty_units() {
    assert_eq!(truncate_preview("  a \n\t b  "), "a b");
    let thirty = "x".repeat(30);
    assert_eq!(truncate_preview(&thirty), thirty);
    let thirty_one = "x".repeat(31);
    assert_eq!(
        truncate_preview(&thirty_one),
        format!("{}…", "x".repeat(29))
    );
    // Whitespace counts after flattening.
    assert_eq!(truncate_preview(&format!("{}\n\n\n", thirty)), thirty);
    // UTF-16 units: 15 emoji are 30 units (kept); 16 are cut to 14 + `…`
    // (the 15th would straddle unit 29; JS keeps half of it).
    let e15 = "😀".repeat(15);
    assert_eq!(truncate_preview(&e15), e15);
    assert_eq!(
        truncate_preview(&"😀".repeat(16)),
        format!("{}…", "😀".repeat(14))
    );
    // One-unit non-ASCII: 31 `é` → 29 + `…`.
    assert_eq!(
        truncate_preview(&"é".repeat(31)),
        format!("{}…", "é".repeat(29))
    );
}

#[test]
fn search_urls_encode_as_encode_uri_component() {
    assert_eq!(
        google_search_url("a&b=c/d?é ~*'()!"),
        "https://www.google.com/search?q=a%26b%3Dc%2Fd%3F%C3%A9%20~*'()!"
    );
    assert_eq!(
        duckduckgo_search_url("#1"),
        "https://duckduckgo.com/?q=%231"
    );
}

#[test]
fn js_whitespace_is_trim_s_set() {
    for c in [
        '\t', '\n', '\u{b}', '\u{c}', '\r', ' ', '\u{a0}', '\u{1680}', '\u{2000}', '\u{200a}',
        '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}', '\u{feff}',
    ] {
        assert!(is_js_space(c), "{c:?}");
    }
    // NEL is Unicode whitespace but not JS's; ZWSP is neither.
    for c in [
        '\u{85}', '\u{200b}', 'a', '\u{1fff}', '\u{200b}', '\u{3001}',
    ] {
        assert!(!is_js_space(c), "{c:?}");
    }
    assert_eq!(js_trim("\u{feff} a \u{85}"), "a \u{85}");
}

#[test]
fn tidy_separators_drops_leading_trailing_and_doubled_ones() {
    let item = |l: &str| Entry::Item {
        label: l.to_owned(),
        enabled: true,
        command: None,
    };
    let s = Entry::Separator;
    assert_eq!(
        tidy_separators(vec![
            s.clone(),
            s.clone(),
            item("a"),
            s.clone(),
            s.clone(),
            item("b"),
            s.clone(),
            s.clone()
        ]),
        vec![item("a"), s.clone(), item("b")]
    );
    assert_eq!(tidy_separators(vec![s.clone()]), Vec::<Entry>::new());
    assert_eq!(tidy_separators(Vec::new()), Vec::<Entry>::new());
}
