//! The Release notes page in a headless window (`TestAppContext`,
//! CoreText) over the fixture: what each state draws (loading, the build
//! without notes, no user-facing changes, the history), the maintenance
//! checkbox, "Show older releases", "this version", the links, and the
//! unmount and remount. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_gpui_theme::ThemeName;
use claudius_release_notes::data::ReleaseNotesData;
use claudius_release_notes::fixture::{Answer, DEMO_CURRENT, FixtureReleaseNotesData, demo_notes};
use claudius_release_notes::notes::{GITHUB_RELEASES_URL, parse_release_notes};
use claudius_release_notes::page::{Notes, ReleasesPage, format_release_date_at};
use claudius_release_notes::view::{
    CLAUDE_CODE_CHANGELOG_URL, ReleaseNotesEvent, ReleaseNotesScreen,
};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    screen: Entity<ReleaseNotesScreen>,
    data: FixtureReleaseNotesData,
    events: Arc<Mutex<Vec<ReleaseNotesEvent>>>,
    cx: VisualTestContext,
}

fn utc(iso: &str) -> String {
    format_release_date_at(iso, 0)
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn open(app: &mut TestAppContext, data: FixtureReleaseNotesData) -> Ui {
    let notes: Arc<dyn ReleaseNotesData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| {
                    let mut s = ReleaseNotesScreen::new(notes, DEMO_CURRENT, cx);
                    s.set_date_format(utc);
                    s
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(20000.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &ReleaseNotesEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(true, ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn page(&mut self) -> Option<ReleasesPage> {
        self.cx.update(|_, cx| self.screen.read(cx).page().cloned())
    }

    fn sync(&mut self, shown: bool) {
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.sync(shown, ThemeName::Light, cx)));
        self.settle();
    }

    fn events(&self) -> Vec<ReleaseNotesEvent> {
        self.events.lock().unwrap().clone()
    }

    /// The history's cards, by tag, as drawn.
    fn cards(&mut self, tags: &[String]) -> Vec<String> {
        tags.iter()
            .filter(|t| self.drawn(&format!("release-note-{t}")))
            .cloned()
            .collect()
    }
}

const STATIC: [&str; 5] = [
    "release-notes-screen",
    "release-notes-back",
    "release-notes-cc-changelog",
    "release-notes-doctor",
    "release-notes-scroll",
];

#[test]
fn loading_then_the_history() {
    let app = &mut app();
    let data = FixtureReleaseNotesData::with(Answer::Pending);
    let mut ui = open(app, data.clone());
    assert!(ui.drawn("release-notes-loading"));
    for s in STATIC {
        assert!(ui.drawn(s), "{s}");
    }
    for s in [
        "release-notes-history",
        "release-notes-unavailable",
        "release-notes-summary",
        "release-notes-empty",
    ] {
        assert!(!ui.drawn(s), "{s}");
    }
    assert_eq!(ui.page().unwrap().notes, Notes::Loading);
    assert_eq!(data.calls(), 1);
    // The answer lands on the next mount (the shared answer, as the TS's).
    data.set(Answer::Ready(Ok(demo_notes())));
    ui.sync(false);
    assert!(!ui.drawn("release-notes-loading"));
    assert!(ui.page().is_none());
    ui.sync(true);
    assert_eq!(data.calls(), 2);
    assert!(!ui.drawn("release-notes-loading"));
    assert!(ui.drawn("release-notes-history"));
    assert!(ui.drawn("release-notes-summary"));
    assert!(ui.drawn("release-notes-show-maintenance"));
    assert!(ui.drawn("release-notes-whats-new"));
    assert!(ui.drawn("release-notes-more"));
    for s in STATIC {
        assert!(ui.drawn(s), "{s}");
    }
}

#[test]
fn the_history_pages_and_filters() {
    let app = &mut app();
    let mut ui = open(app, FixtureReleaseNotesData::demo());
    let all: Vec<String> = demo_notes().iter().map(|n| n.tag.clone()).collect();
    let listed: Vec<String> = demo_notes()
        .iter()
        .filter(|n| n.shown > 0)
        .map(|n| n.tag.clone())
        .collect();
    assert_eq!(ui.cards(&all), listed[..25].to_vec());
    // "this version" on the current build's release only.
    assert!(ui.drawn(&format!("release-note-current-{DEMO_CURRENT}")));
    assert!(!ui.drawn(&format!("release-note-current-{}", listed[1])));
    // The newest has groups, entries and hidden commits.
    assert!(ui.drawn("changelog-group-feat"));
    assert!(ui.drawn(&format!("release-note-hidden-{DEMO_CURRENT}")));
    assert!(ui.drawn(&format!("release-note-diff-{DEMO_CURRENT}")));
    // Show older releases: the last 4.
    ui.click("release-notes-more");
    assert_eq!(ui.cards(&all), listed);
    assert!(!ui.drawn("release-notes-more"));
    assert_eq!(ui.page().unwrap().limit, 50);
    // The maintenance ones, with their note.
    ui.click("release-notes-show-maintenance");
    assert!(ui.page().unwrap().show_maintenance);
    assert_eq!(ui.cards(&all), all);
    let maintenance = demo_notes()
        .iter()
        .find(|n| n.shown == 0)
        .unwrap()
        .tag
        .clone();
    assert!(ui.drawn(&format!("release-note-maintenance-{maintenance}")));
    assert!(!ui.drawn(&format!("release-note-hidden-{maintenance}")));
    // And off again.
    ui.click("release-notes-show-maintenance");
    assert_eq!(ui.cards(&all), listed);
}

#[test]
fn the_maintenance_checkbox_keeps_the_page_step() {
    let app = &mut app();
    let mut ui = open(app, FixtureReleaseNotesData::demo());
    let all: Vec<String> = demo_notes().iter().map(|n| n.tag.clone()).collect();
    ui.click("release-notes-show-maintenance");
    // 25 of all 40, 15 more.
    assert_eq!(ui.cards(&all), all[..25].to_vec());
    assert_eq!(ui.page().unwrap().more(), 15);
    ui.click("release-notes-more");
    assert_eq!(ui.cards(&all), all);
}

#[test]
fn a_build_without_notes() {
    let app = &mut app();
    let mut ui = open(app, FixtureReleaseNotesData::unavailable());
    assert!(ui.drawn("release-notes-unavailable"));
    assert!(ui.drawn("release-notes-github"));
    for s in [
        "release-notes-loading",
        "release-notes-summary",
        "release-notes-history",
        "release-notes-whats-new",
    ] {
        assert!(!ui.drawn(s), "{s}");
    }
    ui.click("release-notes-github");
    assert_eq!(
        ui.events(),
        vec![ReleaseNotesEvent::External(GITHUB_RELEASES_URL.into())]
    );
    // A remount asks again (a failure isn't kept).
    ui.sync(false);
    ui.sync(true);
    assert_eq!(ui.data.calls(), 2);
}

#[test]
fn no_releases_and_only_maintenance() {
    let app = &mut app();
    let mut ui = open(app, FixtureReleaseNotesData::empty());
    assert!(ui.drawn("release-notes-summary"));
    assert!(ui.drawn("release-notes-empty"));
    assert!(ui.drawn("release-notes-whats-new"));
    assert!(!ui.drawn("release-notes-show-maintenance"));
    assert!(!ui.drawn("release-notes-history"));
    assert!(!ui.drawn("release-notes-more"));

    let only = parse_release_notes(&json!({"releases": [
        {"tag": "v0.3.2.0", "previous": "v0.3.1.0", "date": "2026-01-02T00:00:00Z",
         "commits": [{"sha": "a", "subject": "chore: x"}]}
    ]}));
    let mut ui = open(
        &mut self::app(),
        FixtureReleaseNotesData::with(Answer::Ready(Ok(only))),
    );
    assert!(ui.drawn("release-notes-empty"));
    assert!(ui.drawn("release-notes-show-maintenance"));
    ui.click("release-notes-show-maintenance");
    assert!(!ui.drawn("release-notes-empty"));
    assert!(ui.drawn("release-note-maintenance-v0.3.2.0"));
}

#[test]
fn the_links() {
    let app = &mut app();
    let mut ui = open(app, FixtureReleaseNotesData::demo());
    ui.click("release-notes-back");
    ui.click("release-notes-whats-new");
    ui.click(&format!("release-note-diff-{DEMO_CURRENT}"));
    ui.click("release-notes-cc-changelog");
    ui.click("release-notes-doctor");
    let compare = demo_notes()[0].compare_url.clone();
    assert_eq!(
        ui.events(),
        vec![
            ReleaseNotesEvent::Navigate("/".into()),
            ReleaseNotesEvent::OpenWhatsNew,
            ReleaseNotesEvent::External(compare),
            ReleaseNotesEvent::External(CLAUDE_CODE_CHANGELOG_URL.into()),
            ReleaseNotesEvent::Navigate("/doctor".into()),
        ]
    );
    assert_eq!(
        CLAUDE_CODE_CHANGELOG_URL,
        "https://docs.claude.com/en/release-notes/claude-code"
    );
}

#[test]
fn an_answer_for_an_earlier_mount_is_dropped() {
    let app = &mut app();
    let data = FixtureReleaseNotesData::with(Answer::Pending);
    let first = data.defer();
    let mut ui = open(app, data.clone());
    assert!(ui.drawn("release-notes-loading"));
    // Leave and come back while the first answer is in flight.
    data.set(Answer::Pending);
    ui.sync(false);
    ui.sync(true);
    assert_eq!(data.calls(), 2);
    first.send(Ok(demo_notes())).unwrap();
    ui.settle();
    assert_eq!(ui.page().unwrap().notes, Notes::Loading);
    assert!(ui.drawn("release-notes-loading"));
    // The current mount's answer lands.
    let second = data.defer();
    ui.sync(false);
    ui.sync(true);
    second.send(Err("release notes: HTTP 404".into())).unwrap();
    ui.settle();
    assert_eq!(ui.page().unwrap().notes, Notes::Unavailable);
}

/// tests/e2e/whats-new.spec.ts's history half: user-facing releases only,
/// newest first; release-machinery and docs commits counted, not listed;
/// the maintenance one behind the checkbox.
#[test]
fn the_whats_new_spec_history() {
    let fixture = json!({"version": 1, "head": null, "releases": [
        {"tag": "v0.0.1.3", "previous": "v0.0.1.2", "date": "2026-11-10T07:43:41Z", "commits": [
            {"sha": "c3000001", "subject": "feat(chat): show the rename shortcut on hover"},
            {"sha": "c3000002", "subject": "fix(release): pin Linux jobs"},
            {"sha": "c3000003", "subject": "docs: internal note"}]},
        {"tag": "v0.0.1.2", "previous": "v0.0.1.1", "date": "2026-11-09T07:43:41Z", "commits": [
            {"sha": "c2000001", "subject": "chore: refresh analytics [skip ci]"}]},
        {"tag": "v0.0.1.1", "previous": "v0.0.1.0", "date": "2026-11-08T07:43:41Z", "commits": [
            {"sha": "c1000001", "subject": "fix(files): stop the tree flickering"}]}
    ]});
    let notes = parse_release_notes(&fixture);
    let tags: Vec<String> = notes.iter().map(|n| n.tag.clone()).collect();
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureReleaseNotesData::with(Answer::Ready(Ok(notes.clone()))),
    );
    assert_eq!(ui.cards(&tags), ["v0.0.1.3", "v0.0.1.1"]);
    let first = &notes[0];
    assert_eq!(
        first.groups[0].entries[0].text,
        "Show the rename shortcut on hover"
    );
    assert_eq!(first.shown, 1);
    assert!(ui.drawn("changelog-entry-c3000001"));
    assert!(!ui.drawn("changelog-entry-c3000002"));
    assert_eq!(
        claudius_release_notes::page::hidden_label(first).as_deref(),
        Some("+2 internal changes")
    );
    assert!(ui.drawn("release-note-hidden-v0.0.1.3"));
    ui.click("release-notes-show-maintenance");
    assert_eq!(ui.cards(&tags), ["v0.0.1.3", "v0.0.1.2", "v0.0.1.1"]);
    assert!(ui.drawn("release-note-maintenance-v0.0.1.2"));
}

#[test]
fn a_remount_resets_the_list() {
    let app = &mut app();
    let mut ui = open(app, FixtureReleaseNotesData::demo());
    ui.click("release-notes-more");
    ui.click("release-notes-show-maintenance");
    ui.sync(false);
    assert!(ui.page().is_none());
    assert!(!ui.drawn("release-notes-history"));
    ui.sync(true);
    let p = ui.page().unwrap();
    assert_eq!((p.limit, p.show_maintenance), (25, false));
    assert!(ui.drawn("release-notes-more"));
}

/// Coming back to the route mounts a new page with its body at the top,
/// as the browser's fresh `/release-notes` (page.tsx:111), though the
/// screen's scroll handle outlives the page it scrolled (U21p6a); a frame
/// of the shown page keeps the reader's offset. In the app the new page's
/// first frame is the loading one (the answer lands after it), whose short
/// body only clamps a stale offset: in a short window it stays partly
/// scrolled.
#[test]
fn coming_back_to_the_page_opens_its_body_at_the_top() {
    let app = &mut app();
    let data = FixtureReleaseNotesData::demo();
    let answer = data.defer();
    let mut ui = open(app, data.clone());
    ui.cx.simulate_resize(size(px(1100.), px(300.)));
    ui.settle();
    let top = |ui: &mut Ui, s: &'static str| ui.cx.debug_bounds(s).unwrap().origin.y;
    // Where the loading line and the summary sit at the top.
    let loading_at_top = top(&mut ui, "release-notes-loading");
    answer.send(Ok(demo_notes())).unwrap();
    ui.settle();
    let at_top = top(&mut ui, "release-notes-summary");
    let screen = ui.screen.clone();
    let scroll = |ui: &mut Ui, y: f32| {
        ui.cx
            .update(|_, cx| screen.update(cx, |s, _| s.scroll_to(y)));
        ui.settle();
    };

    // The shown page, scrolled: the host's frames keep the offset.
    scroll(&mut ui, 400.);
    ui.sync(true);
    ui.sync(true);
    assert_eq!(top(&mut ui, "release-notes-summary"), at_top - px(400.));

    // Leave, then come back: a new page, at the top. Its first frame is
    // the loading one (the shared answer lands after it), which alone
    // would leave it 170 px down.
    ui.sync(false);
    assert!(!ui.drawn("release-notes-summary"));
    ui.sync(true);
    assert_eq!(data.calls(), 2);
    assert_eq!(top(&mut ui, "release-notes-summary"), at_top);

    // Come back while the answer is on its way: the loading page at the
    // top, then the notes there.
    scroll(&mut ui, 400.);
    let answer = data.defer();
    ui.sync(false);
    ui.sync(true);
    assert_eq!(data.calls(), 3);
    assert_eq!(top(&mut ui, "release-notes-loading"), loading_at_top);
    answer.send(Ok(demo_notes())).unwrap();
    ui.settle();
    assert_eq!(top(&mut ui, "release-notes-summary"), at_top);

    // The new page scrolls as before.
    scroll(&mut ui, 400.);
    assert_eq!(top(&mut ui, "release-notes-summary"), at_top - px(400.));
}

/// `ChangelogGroups`' bullet (ChangelogGroups.tsx:19, U36f): a 4 px dot,
/// `self-start` with `mt-[0.45em]`, so its top is 0.45 x the entry's 12 px
/// under the entry's, on the first of its 19.5 px lines, with a scope pill
/// or without, and however many lines the text wraps to (not centred on
/// them).
#[test]
fn an_entrys_dot_sits_on_its_first_line_as_the_ts_draws_it() {
    use claudius_release_notes::view::{DOT_SIZE, DOT_TOP};
    let long = "a change described at length so that its text wraps onto more lines \
                than one in the release card, the way a long commit subject does when \
                somebody writes a whole paragraph where a short line would do, again \
                and again, until the card is narrower than the text by far";
    let notes = parse_release_notes(&json!({"releases": [
        {"tag": "v0.0.2.0", "previous": "v0.0.1.0", "date": "2026-01-02T00:00:00Z",
         "commits": [
            {"sha": "d0000001", "subject": "feat(skills): edit a skill's front matter in place"},
            {"sha": "d0000002", "subject": "fix: retry the download after a network drop"},
            {"sha": "d0000003", "subject": format!("feat(chat): {long}")}
         ]}
    ]}));
    let mut ui = open(
        &mut app(),
        FixtureReleaseNotesData::with(Answer::Ready(Ok(notes))),
    );
    let mut bounds = |s: String| {
        let s: &'static str = Box::leak(s.into_boxed_str());
        ui.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{s} isn't drawn"))
    };
    assert!((DOT_TOP - 5.4).abs() < 1e-4 && DOT_SIZE == 4.);
    for (sha, lines) in [("d0000001", 1.), ("d0000002", 1.), ("d0000003", 2.)] {
        let entry = bounds(format!("changelog-entry-{sha}"));
        let dot = bounds(format!("changelog-dot-{sha}"));
        // Bounds snap to the device's half pixels: 5.4 lands on 5.5.
        let top = f32::from(dot.top() - entry.top());
        assert!(
            (top - 5.4).abs() <= 0.25,
            "{sha}: the dot's top is {top} under"
        );
        assert_eq!(dot.size, size(px(4.), px(4.)), "{sha}");
        assert_eq!(dot.left(), entry.left(), "{sha}");
        let height = f32::from(entry.size.height);
        if lines == 1. {
            assert!((height - 19.5).abs() < 0.01, "{sha}: {height}");
        } else {
            assert!(height >= lines * 19.5 - 0.01, "{sha} wraps: {height}");
        }
    }
}

#[test]
fn changelog_search_and_new_since_update_badges() {
    use claudius_release_notes::notes::SeenVersions;

    let app = &mut app();
    let mut ui = open(app, FixtureReleaseNotesData::demo());
    assert!(ui.drawn("changelog-title"));
    assert!(ui.drawn("release-notes-search"));
    assert!(!ui.drawn("release-notes-new-summary"));

    // Mark an upgrade from the 3rd demo note: top 2 user-facing releases get the badge.
    let notes = demo_notes();
    let baseline = notes[2].tag.clone();
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.set_seen_versions(
                SeenVersions {
                    last_seen: Some(DEMO_CURRENT.trim_start_matches('v').into()),
                    previous_seen: Some(baseline.trim_start_matches('v').into()),
                },
                cx,
            );
        });
    });
    ui.settle();
    assert!(ui.drawn("release-notes-new-summary"));
    assert!(ui.drawn(&format!("release-notes-new-since-{DEMO_CURRENT}")));
    assert!(!ui.drawn(&format!("release-notes-new-since-{baseline}")));

    // Search hides the maintenance toggle and filters to matching releases.
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| s.act(|p| p.set_query(DEMO_CURRENT), cx));
    });
    ui.settle();
    assert!(!ui.drawn("release-notes-show-maintenance"));
    assert!(ui.drawn(&format!("release-note-{DEMO_CURRENT}")));
    assert!(!ui.drawn(&format!("release-note-{baseline}")));

    // Non-matching query shows the no-matches empty state.
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| s.act(|p| p.set_query("no-such-xyz-999"), cx));
    });
    ui.settle();
    assert!(ui.drawn("release-notes-no-matches"));
    assert!(!ui.drawn("release-notes-history"));
}

// ---- U21p13n: the text boxes --------------------------------------------------

impl Ui {
    /// The box `selector` draws, and the line of the text field inside it
    /// (its editor, as `claudius_a11y`'s probe finds it).
    fn text_box(
        &mut self,
        selector: &str,
    ) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let frame = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"));
        let line = self.cx.update(|window, _| {
            claudius_a11y::probe::fields(window)
                .into_iter()
                .find(|f| frame.contains(&f.bounds.center()))
                .map(|f| f.bounds)
        });
        (
            frame,
            line.unwrap_or_else(|| panic!("{selector} holds no text field")),
        )
    }

    /// U21p13n: `selector` is the TS's box as headless Chromium draws it
    /// (`rust/scripts/text-inputs-chromium.test.mjs`): `height` tall, its
    /// text `left` px in, on a `line` px line `top` px down. GPUI lays the
    /// line out at a whole pixel, centred on the TS's.
    #[track_caller]
    fn assert_text_box(&mut self, selector: &str, height: f32, left: f32, top: f32, line: f32) {
        let (frame, editor) = self.text_box(selector);
        let at = |v: gpui::Pixels| f32::from(v);
        let (h, x, l, y) = (
            at(frame.size.height),
            at(editor.left() - frame.left()),
            at(editor.size.height),
            at(editor.top() - frame.top()),
        );
        let top = top + (line - line.round()) / 2.;
        let drawn = format!(
            "{selector}: {h} px tall, its text {x} px in on a {l} px line {y} px down; the TS's {height}, {left}, {line}, {top}"
        );
        assert_eq!(h, height, "{drawn}");
        assert!((x - left).abs() <= 0.5, "{drawn}");
        assert_eq!(l, line.round(), "{drawn}");
        assert!((y - top).abs() <= 0.5, "{drawn}");
    }
}

/// U21p13n: the search is the TS's `py-1.5 pl-8 pr-3 text-sm` box
/// (page.tsx:84-95): 34 px, the text 33 px in (the border and `pl-8`) on a
/// 20 px line 7 px down; not 42 px around gpui-component's 32 px input with
/// 10 px of padding of its own.
#[test]
fn the_search_is_the_ts_s_box() {
    let app = &mut app();
    let mut ui = open(app, FixtureReleaseNotesData::demo());
    ui.assert_text_box("release-notes-search", 34., 33., 7., 20.);
}

/// U21p13n3: the search's 14 px icon sits where Chromium draws the TS's
/// `absolute left-2.5 top-1/2 -translate-y-1/2` (page.tsx:83,
/// `rust/scripts/text-inputs-chromium.test.mjs`): on the box's wrapper, so
/// 10 px from the box's outer edge and centred in its 34 px, 10 down.
#[test]
fn the_search_icon_sits_where_the_ts_s_does() {
    let app = &mut app();
    let mut ui = open(app, FixtureReleaseNotesData::demo());
    let field = ui.cx.debug_bounds("release-notes-search").unwrap();
    let icon = ui.cx.debug_bounds("release-notes-search-icon").unwrap();
    let at = |v: gpui::Pixels| f32::from(v);
    assert_eq!(
        (
            at(icon.left() - field.left()),
            at(icon.top() - field.top()),
            at(icon.size.width),
            at(icon.size.height),
        ),
        (10., 10., 14., 14.)
    );
}
