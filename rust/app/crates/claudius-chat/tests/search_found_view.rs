//! The Grep / Glob rows' found count and found files on screen (U21p11e,
//! CC 2.1.336; `ToolCall.tsx`:454-461, :527-575), in a headless GPUI window
//! (`TestAppContext`, CoreText):
//!
//! - `cc_parity_2_1_336_search_found_files` ports
//!   `tests/e2e/cc-parity-2.1.336-search-found-files.spec.ts` over the
//!   spec's own events: the three counts, no list on the count-mode row,
//!   eight links and "Show 2 more" on the Glob row, three on the Grep row,
//!   nine links and the plain path after "Show 2 more", and a found file
//!   opening the Files page.
//! - The list lays out as `rust/scripts/search-found-layout.test.mjs`
//!   measures the TS one in Chromium, at 1000 px and at 2xl.
//! - The links and the toggle are keyboard controls (`claudius-a11y`'s
//!   probe): the list a List named "Files found by Glob", each link a Link
//!   named by its path and described by its title, the toggle a Button
//!   named by its text, all reached and pressed by Tab and Enter.
//!
//! The selectors are the TS `data-testid`s, scoped by the call's tool_use
//! id: `tool-call-found-count:{label}`, `tool-call-found-files:{id}`,
//! `tool-call-found-file:{id}:{i}`, `tool-call-found-file-plain:{id}:{i}`,
//! `tool-call-found-unlisted:{id}`, `tool-call-found-more:{id}`.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::Role;
use claudius_a11y::probe::{self, Snapshot};
use claudius_chat::TranscriptView;
use claudius_chat::cards::{CallCard, Card, FileLink};
use claudius_chat::fixture::{CARDS_ROOT, DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rows::{AssistantBlock, Row};
use claudius_chat::script::Script;
use claudius_chat::view::{CardAction, found_toggle_strut};
use claudius_gpui_theme::ThemeName;
use gpui::{
    Bounds, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels, TestAppContext,
    TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Light, cx);
    });
    probe::enable();
    cx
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

/// The session in a `width` x `height` window, its files in the fixture's
/// workspace.
fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
    width: f32,
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Light, cx);
        v.set_file_link(
            Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: CARDS_ROOT.into(),
            }),
            cx,
        );
        v
    });
    cx.simulate_resize(size(px(width), px(height)));
    settle(cx);
    (view, cx)
}

fn sel(s: String) -> &'static str {
    s.leak()
}

fn bounds(cx: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(sel(selector))
}

fn drawn(cx: &mut VisualTestContext, selector: String) -> bool {
    bounds(cx, selector).is_some()
}

fn click(cx: &mut VisualTestContext, selector: String) {
    let b = bounds(cx, selector.clone()).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

/// How many `tool-call-found-file:{id}:{i}` links are drawn (from 0 on).
fn links(cx: &mut VisualTestContext, id: &str) -> usize {
    (0..)
        .take_while(|i| drawn(cx, format!("tool-call-found-file:{id}:{i}")))
        .count()
}

/// The call card `id` in the view's rows.
fn card(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, id: &str) -> CallCard {
    cx.update(|_, cx| {
        view.read(cx)
            .transcript()
            .rows
            .iter()
            .find_map(|r| match r {
                Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                    AssistantBlock::Tool(t) if t.id == id => match &t.card {
                        Card::Call(c) => Some(c.clone()),
                        _ => None,
                    },
                    _ => None,
                }),
                _ => None,
            })
            .expect("the card")
    })
}

fn actions(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<CardAction> {
    cx.update(|_, cx| view.read(cx).actions().to_vec())
}

/// The drawn node with role `role` and name `name`.
fn named(cx: &mut VisualTestContext, role: Role, name: &str) -> Option<Snapshot> {
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .find(|s| s.role() == Some(role) && s.name() == Some(name))
    })
}

/// A keyboard control: in the tree, focusable and clickable.
fn control(cx: &mut VisualTestContext, role: Role, name: &str) -> Snapshot {
    let n = named(cx, role, name).unwrap_or_else(|| panic!("{role:?} {name:?} is drawn"));
    assert!(n.in_tree(), "{:?} is in the tree", n.path);
    assert!(n.focusable(), "{name} is focusable");
    assert!(n.clickable(), "{name} is clickable");
    n
}

// ---------------------------------------------------------------- the spec

const GLOB_FILES: [&str; 10] = [
    "lib/shared/cron.ts",
    "lib/shared/schedule-due.ts",
    "lib/shared/schedule-form.ts",
    "lib/shared/schedule-skip.ts",
    "lib/server/scheduler.ts",
    "lib/server/scheduler-store.ts",
    "components/schedule/ScheduleForm.tsx",
    "app/schedule/page.tsx",
    "tests/unit/cron.test.ts",
    "/etc/cron.d/system-job",
];

const GLOB: &str = "toolu_2336_glob";
const GREP: &str = "toolu_2336_grep";
const COUNT: &str = "toolu_2336_count";

/// A call and its result with the engine's structured output.
fn search(s: &mut Script, id: &str, name: &str, input: Value, text: &str, found: Value) {
    s.tool(&format!("msg_{id}"), id, name, input);
    s.tool_result_with(id, text, false, json!({ "tool_use_result": found }));
}

/// The spec's `EVENTS`.
fn spec_lines() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Where is the cron scheduling code, and how often do we call nextFireAfter?");
    search(
        &mut s,
        GLOB,
        "Glob",
        json!({"pattern": "**/*{cron,schedul}*"}),
        &GLOB_FILES.join("\n"),
        json!({"durationMs": 12, "numFiles": GLOB_FILES.len(), "filenames": GLOB_FILES, "truncated": false}),
    );
    // Count and content modes list no files (`filenames: []` from the
    // engine); only files_with_matches does.
    search(
        &mut s,
        GREP,
        "Grep",
        json!({"pattern": "nextFireAfter"}),
        "Found 3 files\nlib/shared/cron.ts\nlib/server/scheduler.ts\ntests/unit/cron.test.ts",
        json!({"mode": "files_with_matches", "numFiles": 3,
               "filenames": ["lib/shared/cron.ts", "lib/server/scheduler.ts", "tests/unit/cron.test.ts"]}),
    );
    search(
        &mut s,
        COUNT,
        "Grep",
        json!({"pattern": "nextFireAfter", "output_mode": "count"}),
        "lib/shared/cron.ts:9\nlib/server/scheduler.ts:4\ntests/unit/cron.test.ts:2",
        json!({"mode": "count", "numFiles": 3, "filenames": [], "numMatches": 15}),
    );
    s.lines()
}

/// `sdk-update-0.3.354-search-stopped.spec.ts`: "a search stopped by a new
/// message says so, a plain timeout does not". Both counts are floors; only
/// the Grep that a new message stopped (`stoppedByMessage`) carries the
/// "stopped by new message" note, after its count on the same row.
#[test]
fn sdk_update_0_3_354_search_stopped() {
    const STOPPED: &str = "toolu_3354_grep";
    const TIMED_OUT: &str = "toolu_3354_glob";
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Find every caller of nextFireAfter.");
    search(
        &mut s,
        STOPPED,
        "Grep",
        json!({"pattern": "nextFireAfter"}),
        "Found 2 files\nlib/shared/cron.ts\nlib/server/scheduler.ts",
        json!({"mode": "files_with_matches", "numFiles": 2,
               "filenames": ["lib/shared/cron.ts", "lib/server/scheduler.ts"],
               "timedOut": true, "stoppedByMessage": true}),
    );
    search(
        &mut s,
        TIMED_OUT,
        "Glob",
        json!({"pattern": "**/*cron*"}),
        "lib/shared/cron.ts",
        json!({"durationMs": 9, "numFiles": 1, "filenames": ["lib/shared/cron.ts"],
               "truncated": false, "timedOut": true}),
    );
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines(), 1000., 900.);

    assert!(drawn(cx, "tool-call-found-count:2+ files".into()));
    assert!(drawn(cx, format!("tool-call-found-stopped:{STOPPED}")));
    let found = card(&view, cx, STOPPED).found.expect("the Grep's count");
    assert_eq!(found.stopped, Some("stopped by new message"));
    // Timed out on the clock: still a floor, but no "stopped by" note.
    assert!(drawn(cx, "tool-call-found-count:1+ files".into()));
    assert!(!drawn(cx, format!("tool-call-found-stopped:{TIMED_OUT}")));
    assert_eq!(card(&view, cx, TIMED_OUT).found.unwrap().stopped, None);
    // After the count, on its row, and described by its title.
    let count = bounds(cx, "tool-call-found-count:2+ files".into()).unwrap();
    let note = bounds(cx, format!("tool-call-found-stopped:{STOPPED}")).unwrap();
    assert!(note.left() >= count.right(), "{note:?} after {count:?}");
    assert!((note.center().y - count.center().y).abs() < px(2.));
}

/// `cc-parity-2.1.336-search-found-files.spec.ts`: "Grep and Glob rows
/// count what they found and link the files".
#[test]
fn cc_parity_2_1_336_search_found_files() {
    let mut app = app();
    let (view, cx) = open(&mut app, &spec_lines(), 1000., 1400.);

    for label in ["10 files", "3 files", "15 matches in 3 files"] {
        assert!(
            drawn(cx, format!("tool-call-found-count:{label}")),
            "{label}"
        );
    }
    // Each count on its own row, and only on the rows that found something.
    let count_of = |view: &Entity<TranscriptView>, cx: &mut VisualTestContext, id: &str| {
        card(view, cx, id).found.map(|f| f.label)
    };
    assert_eq!(count_of(&view, cx, GLOB).as_deref(), Some("10 files"));
    assert_eq!(count_of(&view, cx, GREP).as_deref(), Some("3 files"));
    assert_eq!(
        count_of(&view, cx, COUNT).as_deref(),
        Some("15 matches in 3 files")
    );
    assert!(!drawn(cx, format!("tool-call-found-files:{COUNT}")));

    // Eight listed up front, the rest behind "Show 2 more"; the path outside
    // the workspace is plain text, not a link.
    assert!(drawn(cx, format!("tool-call-found-files:{GLOB}")));
    assert_eq!(links(cx, GLOB), 8);
    assert!(drawn(cx, format!("tool-call-found-more:{GLOB}")));
    control(cx, Role::Button, "Show 2 more");
    assert_eq!(links(cx, GREP), 3);
    assert!(!drawn(cx, format!("tool-call-found-more:{GREP}")));

    click(cx, format!("tool-call-found-more:{GLOB}"));
    assert_eq!(links(cx, GLOB), 9);
    assert!(drawn(cx, format!("tool-call-found-file-plain:{GLOB}:9")));
    let files = card(&view, cx, GLOB).found.unwrap().files.unwrap();
    assert_eq!(files.items[9].text(), "/etc/cron.d/system-job");
    assert!(files.items[9].files.is_none());
    control(cx, Role::Button, "Show fewer");

    // A found file opens in the Files view.
    click(cx, format!("tool-call-found-file:{GREP}:0"));
    let actions = actions(&view, cx);
    let [CardAction::OpenFiles(f)] = actions.as_slice() else {
        panic!("{actions:?}")
    };
    assert_eq!(f.href, "/ws1/files?path=lib%2Fshared%2Fcron.ts");
    assert_eq!(
        (f.workspace_id.as_str(), f.rel_path.as_str()),
        ("ws1", "lib/shared/cron.ts")
    );

    // "Show fewer" folds the list back to eight.
    click(cx, format!("tool-call-found-more:{GLOB}"));
    assert_eq!(links(cx, GLOB), 8);
    control(cx, Role::Button, "Show 2 more");
}

// ------------------------------------------------------------------ layout

/// One Glob that kept ten of twenty files (nine in the workspace, one out),
/// after "Show 2 more": ten paths, "and 10 more not listed", "Show fewer".
fn layout_lines() -> Vec<EventLine> {
    let mut files: Vec<String> = (0..9).map(|i| format!("src/mod{i}/index.ts")).collect();
    files.push("/etc/cron.d/system-job".into());
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Where are the modules?");
    search(
        &mut s,
        GLOB,
        "Glob",
        json!({"pattern": "src/**/index.ts"}),
        "",
        json!({"numFiles": 20, "filenames": files, "truncated": true}),
    );
    s.lines()
}

/// Where each part of the expanded list sits, from the list's top-left:
/// `[x, y, height]`.
fn geometry(cx: &mut VisualTestContext) -> Vec<(String, [f32; 3])> {
    let list = bounds(cx, format!("tool-call-found-files:{GLOB}")).expect("the list");
    let mut out = vec![("list".to_owned(), [0., 0., f32::from(list.size.height)])];
    let mut part = |cx: &mut VisualTestContext, name: String, selector: String| {
        let b = bounds(cx, selector.clone()).unwrap_or_else(|| panic!("{selector}"));
        out.push((
            name,
            [
                f32::from(b.origin.x - list.origin.x),
                f32::from(b.origin.y - list.origin.y),
                f32::from(b.size.height),
            ],
        ));
    };
    for i in 0..9 {
        part(
            cx,
            format!("file {i}"),
            format!("tool-call-found-file:{GLOB}:{i}"),
        );
    }
    part(
        cx,
        "plain 9".into(),
        format!("tool-call-found-file-plain:{GLOB}:9"),
    );
    part(
        cx,
        "unlisted".into(),
        format!("tool-call-found-unlisted:{GLOB}"),
    );
    part(cx, "more".into(), format!("tool-call-found-more:{GLOB}"));
    out
}

/// What Chromium lays out (search-found-layout.test.mjs: 16px paths 18px
/// apart from 1px border + 6px padding; the 10px items on the column's
/// line height; the toggle `found_toggle_strut`'s px below the item before
/// it plus 2px; 6px padding under it).
fn chromium(leading: f32, toggle_top: f32) -> Vec<(String, [f32; 3])> {
    let mut out = Vec::new();
    for i in 0..9 {
        out.push((format!("file {i}"), [12., 7. + 18. * i as f32, 16.]));
    }
    out.push(("plain 9".into(), [12., 7. + 18. * 9., 16.]));
    let unlisted = 7. + 18. * 10.;
    out.push(("unlisted".into(), [12., unlisted, leading]));
    let toggle_li = unlisted + leading + 2.;
    out.push(("more".into(), [12., toggle_li + toggle_top, leading]));
    let li_height = toggle_top + leading;
    out.insert(0, ("list".into(), [0., 0., toggle_li + li_height + 6.]));
    out
}

#[test]
fn the_list_lays_out_as_chromium_lays_out_the_ts_one() {
    // 1000 px: 14px text on 28px lines (the toggle's <li> 30px, the button
    // 2px down); 1600 px is 2xl: 17.6px text on 32px lines (35px, 3px).
    for (width, leading, top) in [(1000., 28., 2.), (1600., 32., 3.)] {
        let mut app = app();
        let (_, cx) = open(&mut app, &layout_lines(), width, 1400.);
        click(cx, format!("tool-call-found-more:{GLOB}"));
        let got = geometry(cx);
        assert_eq!(got, chromium(leading, top), "at {width} px");
        // The measured strut: 30 / 2px and 35 / 3px in Chromium.
        let chat_text = if width < 1536. { 14. } else { 17.6 };
        assert_eq!(found_toggle_strut(chat_text, leading), (top, 0.));
    }
}

/// `search-found-layout.test.mjs`'s table: the toggle `<li>`'s height and
/// the button's place in it over Settings' chat text sizes.
#[test]
fn the_toggle_strut_is_chromium_s_over_the_chat_text_sizes() {
    #[rustfmt::skip]
    let table: [(f32, f32, f32, f32); 38] = [
        (28., 10., 28., 0.), (28., 11., 29., 1.), (28., 12., 29., 1.), (28., 12.25, 29., 1.),
        (28., 13., 29., 1.), (28., 14., 30., 2.), (28., 15., 30., 2.), (28., 16., 30., 2.),
        (28., 17., 31., 3.), (28., 17.6, 31., 3.), (28., 18., 31., 3.), (28., 19., 31., 3.),
        (28., 20., 32., 4.), (28., 22., 33., 5.), (28., 24., 33., 5.), (28., 26., 34., 6.),
        (28., 28., 35., 7.), (28., 36., 37., 9.), (28., 48., 42., 14.),
        (32., 10., 32., 0.), (32., 11., 33., 1.), (32., 12., 33., 1.), (32., 12.25, 33., 1.),
        (32., 13., 33., 1.), (32., 14., 34., 2.), (32., 15., 34., 2.), (32., 16., 34., 2.),
        (32., 17., 35., 3.), (32., 17.6, 35., 3.), (32., 18., 35., 3.), (32., 19., 35., 3.),
        (32., 20., 36., 4.), (32., 22., 37., 5.), (32., 24., 37., 5.), (32., 26., 38., 6.),
        (32., 28., 39., 7.), (32., 36., 41., 9.), (32., 48., 46., 14.),
    ];
    for (leading, chat_text, li, top) in table {
        let (above, below) = found_toggle_strut(chat_text, leading);
        assert_eq!(
            (above + leading + below, above),
            (li, top),
            "{chat_text}px on {leading}px lines"
        );
    }
}

// ----------------------------------------------------------- accessibility

#[test]
fn the_links_and_the_toggle_are_keyboard_controls() {
    let mut app = app();
    let (view, cx) = open(&mut app, &spec_lines(), 1000., 1400.);
    let list = named(cx, Role::List, "Files found by Glob").expect("the Glob list");
    assert!(list.in_tree());
    assert!(named(cx, Role::List, "Files found by Grep").is_some());
    let first = control(cx, Role::Link, "lib/shared/cron.ts");
    assert!(first.path.iter().any(|p| p.starts_with("found-files-")));
    // Described by its `title`.
    let all_first: Vec<Snapshot> = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .filter(|s| s.role() == Some(Role::Link) && s.name() == Some("lib/shared/cron.ts"))
            .collect()
    });
    assert_eq!(all_first.len(), 2, "on the Glob row and the Grep row");
    for n in &all_first {
        assert_eq!(n.description(), Some("Open lib/shared/cron.ts in Files"));
    }
    control(cx, Role::Link, "app/schedule/page.tsx");
    // The ninth path is behind the toggle.
    assert!(
        named(cx, Role::Link, "tests/unit/cron.test.ts").is_some(),
        "Grep's"
    );
    control(cx, Role::Button, "Show 2 more");

    // Tab reaches the Glob row's eight links, then its toggle; Enter
    // presses each. (A stop that toggled its card is pressed again to put
    // it back.)
    let mut opened = Vec::new();
    let mut shown = false;
    for _ in 0..40 {
        cx.update(|window, cx| window.focus_next(cx));
        settle(cx);
        let before = cx.update(|_, cx| view.read(cx).options().toggled.clone());
        let acts = actions(&view, cx).len();
        press(cx, "enter");
        let after = cx.update(|_, cx| view.read(cx).options().toggled.clone());
        if let Some(CardAction::OpenFiles(f)) = actions(&view, cx).get(acts) {
            opened.push(f.rel_path.clone());
        }
        if after.iter().any(|k| k.starts_with("found:")) {
            shown = true;
            break;
        }
        if after != before {
            press(cx, "enter");
        }
    }
    assert!(shown, "Tab and Enter reach the toggle");
    assert_eq!(opened, GLOB_FILES[..8]);
    assert_eq!(links(cx, GLOB), 9);
    control(cx, Role::Button, "Show fewer");
}
