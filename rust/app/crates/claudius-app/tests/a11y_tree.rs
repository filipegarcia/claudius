//! Whole-window accessibility tree goldens (U22n), with an assistive
//! technology connected to the shell's headless window through the vendored
//! gpui-pre's test hook (`simulate_a11y_activation`): the chat, the chat
//! with tool cards, the Settings page, a Settings select open, and the
//! command palette (U22h3: the field controls the results, and the
//! highlighted row is the node reported as focused). Each golden is
//! claudius-a11y's `Tree::text`: no node ids, bounds or text runs, and the
//! app's version, dates and clock times written as `<version>`, `<date>`
//! and `<time>`, so it is the same from run to run and in any time zone.
//!
//! `UPDATE_GOLDEN=1 cargo test -p claudius-app --test a11y_tree` rewrites
//! them (`tests/fixtures/a11y_tree_*.txt`); read the diff. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use claudius_a11y::{Role, Tree};
use claudius_app::a11y_dump::{A11yDumper, DumpOutcome, dump_window};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{CARDS_ROOT, DEMO_START_MS, FixtureTranscripts, ids};
use claudius_chat::script;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_settings::Scope;
use claudius_settings::fixture::FixtureSettingsData;
use gpui::{
    AppContext as _, Entity, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext,
    TestDispatcher, TouchPhase, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The fixture shell on its chat route, with a composer and in-memory
/// settings, an assistive technology connected.
/// The clocks' fixed now: ten minutes into the fixtures' demo session.
const NOW: f64 = DEMO_START_MS + 600_000.;

fn open(app: &mut TestAppContext) -> (Entity<Shell>, VisualTestContext) {
    open_with(app, FixtureTranscripts::builtin())
}

/// [`open`] over the transcripts `src`.
fn open_with(
    app: &mut TestAppContext,
    src: Arc<FixtureTranscripts>,
) -> (Entity<Shell>, VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::with_transcripts(
                        data,
                        transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        window,
                        cx,
                    )
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    let settings = Arc::new(FixtureSettingsData::new(HashMap::from([
        (Scope::User, json!({ "model": "opus", "theme": "dark" })),
        (Scope::Project, json!({ "outputStyle": "Explanatory" })),
        (Scope::Local, json!({})),
    ])));
    shell.update(&mut cx, |s, cx| {
        s.set_composer_target(fx, cx);
        s.set_settings_data(settings, "/launch/dir".into(), cx);
    });
    settle(&mut cx);
    // The working row's tip is a cosmetic random roll, and the chat's and
    // the status line's clocks are the wall clock's: fixed, as the site
    // shots fix them, so the goldens stay the same from run to run.
    shell.update(&mut cx, |s, cx| {
        if let Some(view) = s.chat_tab().and_then(|t| s.chat_view(&t)) {
            view.update(cx, |v, cx| {
                v.set_tip_rng(Box::new(|| 0.));
                v.set_now(NOW, cx);
            });
        }
        if let Some(status) = s.status_view() {
            status.update(cx, |v, cx| v.set_now_local(NOW, cx));
        }
    });
    settle(&mut cx);
    assert!(
        cx.update(|window, _| window.debug_a11y_tree_json())
            .is_none(),
        "no tree before an assistive technology connects"
    );
    assert!(
        cx.simulate_a11y_activation(),
        "the test window takes an adapter"
    );
    settle(&mut cx);
    (shell, cx)
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn tree(cx: &mut VisualTestContext) -> Tree {
    cx.update(|window, _| Tree::of(window)).expect("a tree")
}

/// The tree's text, drawn twice: it must not change between two frames.
fn text(cx: &mut VisualTestContext) -> String {
    let first = tree(cx).text();
    settle(cx);
    let second = tree(cx).text();
    assert_eq!(first, second, "the tree changed between two frames");
    stable(&first)
}

/// The tree's text without what depends on the release or the machine: the
/// app's version, and the dates and clock times the fixtures' instants show
/// in the local time zone.
fn stable(text: &str) -> String {
    let text = text.replace(claudius_app::VERSION_DISPLAY, "v<version>");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(c) = rest.chars().next() {
        let after_word = out.ends_with(|p: char| p.is_alphanumeric());
        if let Some(n) = clock_time(rest).filter(|_| !after_word) {
            out.push_str("<time>");
            rest = &rest[n..];
        } else if let Some(n) = date(rest).filter(|_| !after_word) {
            out.push_str("<date>");
            rest = &rest[n..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// The length of the `10:00:21 AM` or `3:15 PM` (with a space or a narrow
/// no-break space, raw or as `{:?}` writes it) `s` starts with.
fn clock_time(s: &str) -> Option<usize> {
    let digits = |s: &str, min: usize, max: usize| {
        let n = s.bytes().take_while(u8::is_ascii_digit).count();
        (min..=max).contains(&n).then_some(n)
    };
    let mut at = digits(s, 1, 2)?;
    for _ in 0..2 {
        match s[at..].strip_prefix(':').and_then(|r| digits(r, 2, 2)) {
            Some(n) => at += 1 + n,
            None => break,
        }
    }
    if !s[..at].contains(':') {
        return None;
    }
    let space = ["\\u{202f}", "\u{202f}", " "]
        .into_iter()
        .find(|p| s[at..].starts_with(p))?;
    at += space.len();
    ["AM", "PM"]
        .iter()
        .any(|m| s[at..].starts_with(m))
        .then_some(at + 2)
}

/// The length of the `Nov 26` or `Nov 26, 2026` `s` starts with.
fn date(s: &str) -> Option<usize> {
    const MONTHS: [&str; 12] = [
        "Jan ", "Feb ", "Mar ", "Apr ", "May ", "Jun ", "Jul ", "Aug ", "Sep ", "Oct ", "Nov ",
        "Dec ",
    ];
    let month = MONTHS.iter().find(|m| s.starts_with(*m))?;
    let mut at = month.len();
    let day = s[at..].bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=2).contains(&day) {
        return None;
    }
    at += day;
    if let Some(r) = s[at..].strip_prefix(", ")
        && r.len() >= 4
        && r.bytes().take(4).all(|b| b.is_ascii_digit())
    {
        at += 6;
    }
    Some(at)
}

fn golden(name: &str, got: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, got).expect("the golden is written");
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    if want != got {
        let at = want
            .lines()
            .zip(got.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| want.lines().count().min(got.lines().count()));
        panic!(
            "{name} differs at line {}:\n  want: {:?}\n  got:  {:?}\n(UPDATE_GOLDEN=1 rewrites it)",
            at + 1,
            want.lines().nth(at),
            got.lines().nth(at),
        );
    }
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    // Wheel `#screen` until the element is in view (the Theme select is
    // far down the Settings page).
    for _ in 0..20 {
        let b = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        let screen = cx.debug_bounds("screen").expect("the #screen container");
        let y = b.center().y;
        if y >= screen.top() + px(10.) && y <= screen.bottom() - px(50.) {
            cx.simulate_click(b.center(), Modifiers::none());
            settle(cx);
            return;
        }
        cx.simulate_event(ScrollEvent {
            position: screen.center(),
            delta: ScrollDelta::Pixels(point(px(0.), screen.center().y - y)),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        settle(cx);
    }
    panic!("{selector} never scrolled into view");
}

/// The tree's `debug_a11y_tree_json` (the dump `CLAUDIUS_A11Y_DUMP` writes)
/// has every node the tree has.
fn assert_json_matches(cx: &mut VisualTestContext) {
    let (json, count) = cx.update(|window, _| {
        (
            window.debug_a11y_tree_json().expect("the JSON dump"),
            window.debug_a11y_tree_update().map(|u| u.nodes.len()),
        )
    });
    let value: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    let nodes = value["nodes"].as_object().expect("nodes").len();
    assert_eq!(Some(nodes), count);
    assert_eq!(value["frame"]["node_count"], json!(nodes));
}

#[test]
fn the_chat_s_tree() {
    let mut app = app();
    let (_shell, mut cx) = open(&mut app);
    let tree = tree(&mut cx);
    // The window, then the shell's landmarks; the transcript's messages.
    assert_eq!(tree.node(tree.root()).unwrap().role(), Role::Window);
    assert!(!tree.find_all(|n| n.role() == Role::Article).is_empty());
    // The platform got the same tree.
    let (sent, updates) = cx.a11y_tree_update();
    assert!(updates > 0);
    assert_eq!(
        sent.expect("an update").nodes.len(),
        cx.update(|w, _| w.debug_a11y_tree_update().unwrap().nodes.len())
    );
    assert_json_matches(&mut cx);
    golden("a11y_tree_chat.txt", &text(&mut cx));
}

#[test]
fn the_chat_with_tool_cards_s_tree() {
    let mut app = app();
    let src = FixtureTranscripts::builtin();
    src.insert(
        ids::DEMO,
        &script::tool_cards(ids::DEMO, DEMO_START_MS, CARDS_ROOT, false),
    );
    let (_shell, mut cx) = open_with(&mut app, src);
    let tree = tree(&mut cx);
    assert!(
        tree.find_all(|n| n.role() == Role::Article).len() > 1,
        "{}",
        tree.text()
    );
    golden("a11y_tree_cards.txt", &text(&mut cx));
}

#[test]
fn the_settings_page_s_tree() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app);
    shell.update(&mut cx, |s, cx| s.navigate(Route::Settings, cx));
    settle(&mut cx);
    // Every text on the page is read, by itself or in a control's name or
    // value (GF924): what isn't says a state the node has, or gives a select
    // its width. Outside the page: the tab strip's keys, the rail's letter
    // and the title.
    let unread = cx.update(|window, _| window.a11y_unread_texts().to_vec());
    let mut unread: Vec<_> = unread.iter().map(|t| t.text.as_ref()).collect();
    unread.sort_unstable();
    unread.dedup();
    let outside = [
        "\u{2318}\u{21e7}[ \u{2318}\u{21e7}]",
        "\u{10302}",
        "Claudius",
    ];
    unread.retain(|t| !outside.contains(t));
    assert_eq!(
        unread,
        [
            "Off",
            "On",
            "Replace built-in lineup (keeps Default)",
            "boolean",
            "json",
            "number",
            "\u{2713}",
        ]
    );
    golden("a11y_tree_settings.txt", &text(&mut cx));
}

#[test]
fn an_open_select_s_option_is_the_active_descendant() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app);
    shell.update(&mut cx, |s, cx| s.navigate(Route::Settings, cx));
    settle(&mut cx);
    click(&mut cx, "settings-theme");
    let tree = tree(&mut cx);
    let combo = tree
        .find(Role::ComboBox, "Theme (CLI rendering)")
        .expect("the select");
    assert_eq!(tree.node(combo).unwrap().is_expanded(), Some(true));
    // The list has the focus, and its selected option stands in for it.
    let focus = tree.node(tree.focus()).unwrap();
    assert_eq!(focus.role(), Role::ListBoxOption);
    assert_eq!(focus.is_selected(), Some(true));
    assert_eq!(focus.label(), Some("dark"));
    golden("a11y_tree_select.txt", &text(&mut cx));
}

#[test]
fn the_palette_s_highlighted_row_is_the_active_descendant() {
    let mut app = app();
    let (shell, mut cx) = open(&mut app);
    cx.simulate_keystrokes("cmd-k");
    settle(&mut cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Palette)
    );
    let check = |cx: &mut VisualTestContext, row: usize| {
        let tree = tree(cx);
        let list = tree
            .find(Role::ListBox, "Command palette results")
            .expect("the results");
        let field = tree
            .find_all(|n| n.label() == Some("Command palette search"))
            .into_iter()
            .next()
            .expect("the field");
        // The field controls the results, and keeps GPUI's focus.
        assert_eq!(tree.node(field).unwrap().controls(), [list]);
        let focus = tree.focus();
        assert_eq!(tree.parent(focus), Some(list));
        let option = tree.node(focus).unwrap();
        assert_eq!(option.role(), Role::ListBoxOption);
        assert_eq!(option.is_selected(), Some(true));
        assert_eq!(option.position_in_set(), Some(row));
    };
    check(&mut cx, 1);
    let palette = cx.read(|cx| shell.read(cx).command_palette().unwrap());
    let field_focused = cx.update(|window, cx| palette.read(cx).focus(cx).is_focused(window));
    assert!(field_focused, "the field keeps the focus for typing");
    golden("a11y_tree_palette.txt", &text(&mut cx));
    // The arrows move the active descendant with the highlight.
    cx.simulate_keystrokes("down down");
    settle(&mut cx);
    check(&mut cx, 3);
    // Typing still goes to the field.
    cx.simulate_input("sett");
    settle(&mut cx);
    let query = cx.read(|cx| palette.read(cx).model().query().to_owned());
    assert_eq!(query, "sett");
    check(&mut cx, 1);
}

/// `CLAUDIUS_A11Y_DUMP`'s writer, over a window with an assistive
/// technology connected (U22n's first half, which a headless window could
/// only check inactive).
#[test]
fn the_dump_is_written_while_an_assistive_technology_is_connected() {
    let mut app = app();
    let (_shell, mut cx) = open(&mut app);
    let target = std::env::temp_dir()
        .join(format!("claudius-a11y-tree-{}", std::process::id()))
        .join("tree.json");
    let (first, second, json) = cx.update(|window, _| {
        assert!(window.is_a11y_active());
        let mut dumper = A11yDumper::new(Some(target.clone()));
        (
            dump_window(&mut dumper, window),
            dump_window(&mut dumper, window),
            window.debug_a11y_tree_json().unwrap(),
        )
    });
    assert_eq!(first, Some(DumpOutcome::Written));
    assert_eq!(second, Some(DumpOutcome::Unchanged));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), json);
    let _ = std::fs::remove_dir_all(target.parent().unwrap());
    // Disconnected, the window builds no tree and writes nothing.
    assert!(cx.simulate_a11y_deactivation());
    settle(&mut cx);
    cx.update(|window, _| {
        assert!(!window.is_a11y_active());
        let mut dumper = A11yDumper::new(Some(target.clone()));
        assert_eq!(dump_window(&mut dumper, window), None);
    });
}
