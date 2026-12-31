//! U36c2o / U36c2u / U36c2t: the find bar's highlights (`TranscriptSearch.tsx`
//! paints every visible text node's matches, `find-in-transcript.ts:91`) reach
//! the boxes past the user rows: an opened reminder's body (SystemPill.tsx:290),
//! an opened compaction summary (:431), a compaction's detail & "show/hide
//! summary" button, a tool card's header & `<pre>`s (ToolCall.tsx:437, :455),
//! and a workflow's JSON (JsonBlock.tsx:44).
//!
//! Every visible text segment that paints find highlights is counted in exact
//! lockstep via `TranscriptView::searchable_rows` so `HL_CURRENT` lands on the
//! exact N-th painted match with zero off-by-one drift, and collapsed content
//! (closed reminder body, closed compaction summary, closed thinking, closed
//! card bodies) is excluded until opened. macOS (CoreText).

#![cfg(target_os = "macos")]

use std::ops::Range;
use std::sync::{Arc, Mutex};

use claudius_chat::TranscriptView;
use claudius_chat::cards::{CallMain, Card, JsonView};
use claudius_chat::find_highlight::{FindHighlight, styled_highlight};
use claudius_chat::fixture::{self, DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rows::{AssistantBlock, Pill, Row};
use claudius_chat::script::Script;
use claudius_chat::verbose::Verbose;
use claudius_chat::view::pre_wrap::PreWrapHandle;
use claudius_chat::{TranscriptChange, TranscriptSource};
use claudius_client::state::ChatState;
use claudius_client::{CompactStats, SystemEntry, SystemEntryKind};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    AppContext as _, Bounds, Entity, HighlightStyle, Modifiers, Pixels, TestAppContext,
    TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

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
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn open<'a>(
    app: &'a mut TestAppContext,
    lines: &[EventLine],
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    open_source(app, Arc::new(src))
}

/// A transcript of a state built by hand.
struct Fixed(Mutex<ChatState>);

impl TranscriptSource for Fixed {
    fn read(&self, _: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        f(&self.0.lock().unwrap());
        true
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        unbounded().1
    }
}

fn open_source(
    app: &mut TestAppContext,
    source: Arc<dyn TranscriptSource>,
) -> (Entity<TranscriptView>, &mut VisualTestContext) {
    let mut view = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let v = cx.new(|cx| {
            let mut v = TranscriptView::new(source, "s", ThemeName::Light, cx);
            v.set_verbose(Verbose::Verbose, cx);
            v
        });
        view = Some(v.clone());
        gpui_kit::base::Root::new(v, window, cx)
    });
    cx.simulate_resize(size(px(1000.), px(1600.)));
    settle(cx);
    (view.expect("the transcript"), cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = bounds(cx, selector);
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn find(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    query: &str,
    current: Option<&str>,
    occurrence: usize,
) {
    let spec = FindHighlight::literal(query, false, current.map(str::to_owned), occurrence);
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_find_highlight(Some(spec), cx)));
    settle(cx);
}

fn pre_wrap(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, key: &str) -> PreWrapHandle {
    cx.update(|_, cx| view.read(cx).pre_wrap(key))
        .unwrap_or_else(|| panic!("{key} is drawn"))
}

fn pill_hits(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    key: &str,
) -> Vec<(Range<usize>, bool)> {
    cx.update(|_, cx| {
        view.read(cx)
            .pill_find_highlights(key)
            .map(ToOwned::to_owned)
    })
    .unwrap_or_else(|| panic!("{key} is drawn"))
}

fn clear_find(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_find_highlight(None, cx)));
    settle(cx);
}

fn rows(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<Row> {
    cx.update(|_, cx| view.read(cx).transcript().rows.clone())
}

/// A find hit's paint: `HL_CURRENT` (`true`) or `HL_ALL` (`false`), by its
/// background; `None` for a run that isn't a find hit (a token's color).
fn hit(style: &HighlightStyle) -> Option<bool> {
    let bg = style.background_color?;
    if Some(bg) == styled_highlight(true).background_color {
        Some(true)
    } else if Some(bg) == styled_highlight(false).background_color {
        Some(false)
    } else {
        None
    }
}

/// The find hits a box paints: each one's byte range and whether it is
/// the current one.
fn hits(handle: &PreWrapHandle) -> Vec<(Range<usize>, bool)> {
    handle
        .highlights()
        .expect("laid out")
        .into_iter()
        .filter_map(|(r, s)| hit(&s).map(|current| (r, current)))
        .collect()
}

/// Every case-insensitive `query` in `text`, each `HL_ALL` but the
/// `current`th.
fn want(text: &str, query: &str, current: Option<usize>) -> Vec<(Range<usize>, bool)> {
    text.to_lowercase()
        .match_indices(query)
        .enumerate()
        .map(|(k, (at, m))| (at..at + m.len(), Some(k) == current))
        .collect()
}

fn system(rows: &[Row], pick: impl Fn(&Pill) -> bool) -> (&str, &Pill) {
    rows.iter()
        .find_map(|r| match r {
            Row::System(s) if pick(&s.pill) => Some((s.uuid.as_str(), &s.pill)),
            _ => None,
        })
        .expect("the pill")
}

fn toggle(view: &Entity<TranscriptView>, cx: &mut VisualTestContext, key: String) {
    cx.update(|_, cx| view.update(cx, |v, cx| v.toggle(key, cx)));
    settle(cx);
}

// ------------------------------- a reminder -------------------------------

const MEMORY: &str = "memory: the memory file\nholds\tmemory notes.";

fn reminder(body: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user(&format!(
        "<system-reminder>\n{body}\n</system-reminder>\nCarry on."
    ));
    s.text("msg_1", "Carrying on.");
    s.result();
    s.lines()
}

/// An opened reminder's body paints every match; the current one is the
/// find bar's count past the title's ("Memory update" holds the first
/// "memory"), so occurrence 1 is the body's first match and occurrence 0
/// (the title's) none of the body's.
#[test]
fn a_reminder_body_paints_its_matches_counted_after_the_title() {
    let mut app = app();
    let (view, cx) = open(&mut app, &reminder(MEMORY));
    let rows = rows(&view, cx);
    let (uuid, pill) = system(&rows, |p| matches!(p, Pill::Reminder { .. }));
    let uuid = uuid.to_owned();
    let Pill::Reminder { title, body, .. } = pill else {
        unreachable!()
    };
    assert_eq!(*title, "Memory update");
    let body = body.to_string();
    assert_eq!(body, MEMORY);
    toggle(&view, cx, format!("pill:{uuid}"));
    let key = format!("pill:{uuid}/body");

    find(&view, cx, "memory", Some(&uuid), 1);
    let got = hits(&pre_wrap(&view, cx, &key));
    assert_eq!(got, want(&body, "memory", Some(0)), "occurrence 1");
    assert_eq!(got.len(), 3);
    // The painted hits agree: the title's is occurrence 0, then the body's.
    let painted: Vec<(String, bool)> = cx
        .update(|_, cx| view.read(cx).painted_find_hits(cx))
        .into_iter()
        .filter(|h| h.message_uuid == uuid)
        .map(|h| (h.text, h.is_current))
        .collect();
    assert_eq!(
        painted,
        [
            ("Memory".into(), false),
            ("memory".into(), true),
            ("memory".into(), false),
            ("memory".into(), false),
        ]
    );

    find(&view, cx, "memory", Some(&uuid), 0);
    let got = hits(&pre_wrap(&view, cx, &key));
    assert_eq!(
        got,
        want(&body, "memory", None),
        "occurrence 0: the title's"
    );

    find(&view, cx, "memory", Some(&uuid), 3);
    let got = hits(&pre_wrap(&view, cx, &key));
    assert_eq!(got, want(&body, "memory", Some(2)), "occurrence 3");
}

// ------------------------------ a compaction ------------------------------

const SUMMARY: &str = "The conversation so far:\n\ta conversation about the conversation.";

fn compaction(summary: &str) -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Carry on.");
    s.text("msg_1", "Carrying on.");
    s.result();
    s.compact_summary(summary);
    s.user("And then?");
    s.text("msg_2", "Then the rest.");
    s.result();
    s.lines()
}

/// An opened compaction summary paints every match, counted on from its
/// label's ("Compacted earlier conversation") and its stats' (none here).
#[test]
fn a_compaction_summary_paints_its_matches_counted_after_the_label() {
    let mut app = app();
    let (view, cx) = open(&mut app, &compaction(SUMMARY));
    let rows = rows(&view, cx);
    let (uuid, pill) = system(&rows, |p| matches!(p, Pill::Compaction { .. }));
    let uuid = uuid.to_owned();
    let Pill::Compaction { label, stats, .. } = pill else {
        unreachable!()
    };
    assert_eq!(label, "Compacted earlier conversation");
    assert_eq!(*stats, None);
    toggle(&view, cx, format!("pill:{uuid}"));
    let rows = self::rows(&view, cx);
    let (_, pill) = system(&rows, |p| matches!(p, Pill::Compaction { .. }));
    let Pill::Compaction {
        summary: Some(summary),
        expanded: true,
        ..
    } = pill
    else {
        panic!("the summary shows: {pill:?}")
    };
    let summary = summary.to_string();
    let key = format!("pill:{uuid}/summary");

    find(&view, cx, "conversation", Some(&uuid), 1);
    let got = hits(&pre_wrap(&view, cx, &key));
    assert_eq!(got, want(&summary, "conversation", Some(0)), "occurrence 1");
    assert_eq!(got.len(), 3);

    find(&view, cx, "conversation", Some(&uuid), 0);
    let got = hits(&pre_wrap(&view, cx, &key));
    assert_eq!(got, want(&summary, "conversation", None), "the label's");

    find(&view, cx, "conversation", Some(&uuid), 2);
    let got = hits(&pre_wrap(&view, cx, &key));
    assert_eq!(got, want(&summary, "conversation", Some(1)), "occurrence 2");
}

/// A compaction's detail ("— {detail}") is counted and painted in visual order
/// between label/stats and the opened summary (U36c2t), so occurrence 1 lands
/// on the detail and occurrence 2 lands on the summary's first match.
#[test]
fn a_compaction_s_detail_is_counted_and_advances_current() {
    let mut state = fixture::replay("s", &compaction(SUMMARY));
    let boundary = state
        .system_entries
        .iter_mut()
        .find(|e| e.kind == SystemEntryKind::CompactBoundary)
        .expect("the boundary");
    boundary.detail = Some("the conversation's detail".into());
    let mut app = app();
    let (view, cx) = open_source(&mut app, Arc::new(Fixed(Mutex::new(state))));
    let rows = rows(&view, cx);
    let (uuid, pill) = system(&rows, |p| matches!(p, Pill::Compaction { .. }));
    let uuid = uuid.to_owned();
    assert!(
        matches!(
            pill,
            Pill::Compaction {
                detail: Some(_),
                ..
            }
        ),
        "{pill:?}"
    );
    toggle(&view, cx, format!("pill:{uuid}"));
    let rows = self::rows(&view, cx);
    let (_, pill) = system(&rows, |p| matches!(p, Pill::Compaction { .. }));
    let Pill::Compaction {
        summary: Some(summary),
        ..
    } = pill
    else {
        panic!("the summary shows: {pill:?}")
    };
    let summary = summary.to_string();

    // Occurrence 1 is the detail; occurrence 2 is the summary's first match.
    find(&view, cx, "conversation", Some(&uuid), 1);
    let dash = "— ".len();
    assert_eq!(
        pill_hits(&view, cx, &format!("pill:{uuid}/detail")),
        [(dash + 4..dash + 16, true)]
    );
    let got = hits(&pre_wrap(&view, cx, &format!("pill:{uuid}/summary")));
    assert_eq!(got, want(&summary, "conversation", None));

    find(&view, cx, "conversation", Some(&uuid), 2);
    assert_eq!(
        pill_hits(&view, cx, &format!("pill:{uuid}/detail")),
        [(dash + 4..dash + 16, false)]
    );
    let got = hits(&pre_wrap(&view, cx, &format!("pill:{uuid}/summary")));
    assert_eq!(got, want(&summary, "conversation", Some(0)));
    let painted: Vec<(String, bool)> = cx
        .update(|_, cx| view.read(cx).painted_find_hits(cx))
        .into_iter()
        .filter(|h| h.message_uuid == uuid)
        .map(|h| (h.text, h.is_current))
        .collect();
    assert_eq!(
        painted,
        [
            ("conversation".into(), false),
            ("conversation".into(), false),
            ("conversation".into(), true),
            ("conversation".into(), false),
            ("conversation".into(), false),
        ],
        "the label's, the detail's, then the summary's"
    );
}

// ------------------------------ a tool card -------------------------------

fn tools(rows: &[Row]) -> Vec<(String, Card)> {
    rows.iter()
        .filter_map(|r| match r {
            Row::Assistant(a) => Some(a),
            _ => None,
        })
        .flat_map(|a| {
            a.blocks.iter().filter_map(move |b| match b {
                AssistantBlock::Tool(t) => Some((a.uuid.clone(), t.card.clone())),
                _ => None,
            })
        })
        .collect()
}

/// An opened tool call's input and result `<pre>`s paint every match and are
/// counted in lockstep (U36c2t), so occurrences 0, 1, 2 each become `HL_CURRENT`
/// across input and result.
#[test]
fn a_tool_card_s_pres_paint_every_match_and_advance_current() {
    let result = "tabs one\n\ttabs two\n";
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run it.");
    s.tool(
        "msg_1",
        "toolu_1",
        "Bash",
        json!({"command": "cat tabs.txt"}),
    );
    s.tool_result("toolu_1", result, false);
    s.result();
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines());
    click(cx, "tool-toggle:Bash");
    let (uuid, card) = tools(&rows(&view, cx)).remove(0);
    let Card::Call(call) = card else {
        panic!("a call card")
    };
    let body = call.body.expect("open");
    let CallMain::Input { json: input, .. } = body.main else {
        panic!("its input")
    };
    let output = body.result.expect("its result").text;

    // Occurrence 0: input's "tabs" is HL_CURRENT; result's two are HL_ALL.
    find(&view, cx, "tabs", Some(&uuid), 0);
    let got = hits(&pre_wrap(&view, cx, &format!("pre:{}", input.key)));
    assert_eq!(got, want(&input.text, "tabs", Some(0)), "the input");
    assert_eq!(got.len(), 1);
    let got = hits(&pre_wrap(&view, cx, &format!("pre:{}", output.key)));
    assert_eq!(got, want(&output.text, "tabs", None), "the result");
    assert_eq!(got.len(), 2);
    let painted: Vec<(String, bool)> = cx
        .update(|_, cx| view.read(cx).painted_find_hits(cx))
        .into_iter()
        .map(|h| (h.text, h.is_current))
        .collect();
    assert_eq!(
        painted,
        [
            ("tabs".into(), true),
            ("tabs".into(), false),
            ("tabs".into(), false),
        ],
    );

    // Occurrence 2: result's second "tabs" is HL_CURRENT.
    find(&view, cx, "tabs", Some(&uuid), 2);
    let got = hits(&pre_wrap(&view, cx, &format!("pre:{}", input.key)));
    assert_eq!(got, want(&input.text, "tabs", None), "the input");
    let got = hits(&pre_wrap(&view, cx, &format!("pre:{}", output.key)));
    assert_eq!(got, want(&output.text, "tabs", Some(1)), "the result");

    // No find: nothing painted.
    cx.update(|_, cx| view.update(cx, |v, cx| v.set_find_highlight(None, cx)));
    settle(cx);
    let got = pre_wrap(&view, cx, &format!("pre:{}", output.key));
    assert_eq!(got.highlights(), Some(Vec::new()));
}

/// A workflow's Args JSON paints every match over its tokens' colors and
/// counts them in lockstep (U36c2t): occurrence 0 is `HL_CURRENT`, occurrence
/// 1 is `HL_ALL`, and every other byte keeps its token's color.
#[test]
fn a_workflow_s_json_paints_matches_over_its_token_colors() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Run it.");
    s.tool(
        "msg_1",
        "toolu_W",
        "Workflow",
        json!({"script": "export default 1", "args": {"find": "find me", "count": 2}}),
    );
    s.tool_result("toolu_W", "done", false);
    s.result();
    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines());
    click(cx, "workflow-toggle");
    click(cx, "details:Args");
    let (uuid, card) = tools(&rows(&view, cx)).remove(0);
    let Card::Workflow(w) = card else {
        panic!("a workflow card")
    };
    let JsonView { key, tokens, .. } = w
        .body
        .expect("open")
        .args
        .expect("its args")
        .body
        .expect("opened");
    let text: String = tokens
        .expect("expanded")
        .iter()
        .map(|(t, _)| t.as_str())
        .collect();
    let key = format!("json:{key}");
    let before = pre_wrap(&view, cx, &key).highlights().expect("laid out");
    assert!(before.iter().all(|(_, s)| hit(s).is_none()));

    find(&view, cx, "find", Some(&uuid), 0);
    let after = pre_wrap(&view, cx, &key).highlights().expect("laid out");
    let found: Vec<_> = after
        .iter()
        .filter_map(|(r, s)| hit(s).map(|c| (r.clone(), c)))
        .collect();
    assert_eq!(found, want(&text, "find", Some(0)));
    assert_eq!(found.len(), 2);
    // Byte by byte: a hit in the find's colors (current vs all), every other
    // byte in its token's.
    let style_at = |runs: &[(Range<usize>, HighlightStyle)], i: usize| {
        runs.iter().find(|(r, _)| r.contains(&i)).map(|(_, s)| *s)
    };
    for i in 0..text.len() {
        let got = style_at(&after, i).expect("every byte is styled");
        if let Some((_, is_current)) = found.iter().find(|(r, _)| r.contains(&i)) {
            assert_eq!(got.color, styled_highlight(*is_current).color, "byte {i}");
            assert_eq!(
                got.background_color,
                styled_highlight(*is_current).background_color,
                "byte {i}"
            );
        } else {
            assert_eq!(Some(got), style_at(&before, i), "byte {i}: its token's");
        }
    }
}

// --------------------- pills' one-line texts (U36c2u) ---------------------

/// A reminder's title (`— {title}`) paints its find hits, advances
/// `current_occurrence` into the opened body in visual order, agrees with
/// `painted_find_hits`, and clears on empty query and Esc (`None`).
#[test]
fn a_reminder_title_and_body_paint_and_advance_current_and_clear() {
    let mut app = app();
    let (view, cx) = open(&mut app, &reminder(MEMORY));
    let rows = rows(&view, cx);
    let (uuid, pill) = system(&rows, |p| matches!(p, Pill::Reminder { .. }));
    let uuid = uuid.to_owned();
    let Pill::Reminder { title, body, .. } = pill else {
        unreachable!()
    };
    assert_eq!(*title, "Memory update");
    let body = body.to_string();
    toggle(&view, cx, format!("pill:{uuid}"));
    let title_key = format!("pill:{uuid}/title");
    let body_key = format!("pill:{uuid}/body");
    let dash = "— ".len();

    // Occurrence 0: the title's "Memory" is HL_CURRENT; body's 3 are HL_ALL.
    find(&view, cx, "memory", Some(&uuid), 0);
    assert_eq!(pill_hits(&view, cx, &title_key), [(dash..dash + 6, true)]);
    assert_eq!(
        hits(&pre_wrap(&view, cx, &body_key)),
        want(&body, "memory", None)
    );
    let painted: Vec<(String, bool)> = cx
        .update(|_, cx| view.read(cx).painted_find_hits(cx))
        .into_iter()
        .filter(|h| h.message_uuid == uuid)
        .map(|h| (h.text, h.is_current))
        .collect();
    assert_eq!(
        painted,
        [
            ("Memory".into(), true),
            ("memory".into(), false),
            ("memory".into(), false),
            ("memory".into(), false),
        ]
    );

    // Occurrence 1: title drops to HL_ALL; body's first hit is HL_CURRENT.
    find(&view, cx, "memory", Some(&uuid), 1);
    assert_eq!(pill_hits(&view, cx, &title_key), [(dash..dash + 6, false)]);
    assert_eq!(
        hits(&pre_wrap(&view, cx, &body_key)),
        want(&body, "memory", Some(0))
    );

    // Empty query clears both title and body highlights.
    find(&view, cx, "", Some(&uuid), 0);
    assert!(pill_hits(&view, cx, &title_key).is_empty());
    assert!(hits(&pre_wrap(&view, cx, &body_key)).is_empty());
    assert!(
        cx.update(|_, cx| view.read(cx).painted_find_hits(cx))
            .is_empty()
    );

    // Re-apply then clear (Esc / None): highlights and painted_find_hits clear.
    find(&view, cx, "memory", Some(&uuid), 0);
    assert_eq!(pill_hits(&view, cx, &title_key).len(), 1);
    clear_find(&view, cx);
    assert!(pill_hits(&view, cx, &title_key).is_empty());
    assert!(hits(&pre_wrap(&view, cx, &body_key)).is_empty());
    assert!(
        cx.update(|_, cx| view.read(cx).painted_find_hits(cx))
            .is_empty()
    );
}

/// A compaction's label, stats, detail and summary all paint and count their
/// find hits in visual order: `current_occurrence` advances across
/// label -> stats -> detail -> summary (U36c2t), and everything clears on
/// Esc (`None`).
#[test]
fn a_compaction_label_stats_detail_and_summary_paint_and_advance_current() {
    let mut state = fixture::replay("s", &compaction("Saved tokens in summary."));
    let boundary = state
        .system_entries
        .iter_mut()
        .find(|e| e.kind == SystemEntryKind::CompactBoundary)
        .expect("the boundary");
    boundary.label = "Compacted tokens".into();
    boundary.compact_stats = Some(CompactStats {
        pre_tokens: Some(1200.0),
        post_tokens: Some(300.0),
        duration_ms: None,
        trigger: None,
    });
    boundary.detail = Some("extra tokens detail".into());

    let mut app = app();
    let (view, cx) = open_source(&mut app, Arc::new(Fixed(Mutex::new(state))));
    let rows = rows(&view, cx);
    let (uuid, pill) = system(&rows, |p| matches!(p, Pill::Compaction { .. }));
    let uuid = uuid.to_owned();
    let Pill::Compaction {
        label,
        stats: Some(stats),
        detail: Some(detail),
        ..
    } = pill
    else {
        panic!("expected compaction with stats and detail: {pill:?}");
    };
    let label = label.clone();
    let stats = stats.clone();
    let detail = detail.clone();
    assert_eq!(label, "Compacted tokens");
    assert_eq!(stats, "1,200→300 tokens");
    assert_eq!(detail, "extra tokens detail");

    toggle(&view, cx, format!("pill:{uuid}"));
    let rows = self::rows(&view, cx);
    let (_, pill) = system(&rows, |p| matches!(p, Pill::Compaction { .. }));
    let Pill::Compaction {
        summary: Some(summary),
        expanded: true,
        ..
    } = pill
    else {
        panic!("expected expanded compaction summary: {pill:?}");
    };
    let summary = summary.to_string();

    let label_key = format!("pill:{uuid}/label");
    let stats_key = format!("pill:{uuid}/stats");
    let detail_key = format!("pill:{uuid}/detail");
    let summary_key = format!("pill:{uuid}/summary");

    let dot = "· ".len();
    let dash = "— ".len();
    let stats_at = stats.find("tokens").unwrap();
    let detail_at = detail.find("tokens").unwrap();
    let label_at = label.find("tokens").unwrap();

    // Occurrence 0: label is HL_CURRENT; stats, detail, summary HL_ALL.
    find(&view, cx, "tokens", Some(&uuid), 0);
    assert_eq!(
        pill_hits(&view, cx, &label_key),
        [(label_at..label_at + 6, true)]
    );
    assert_eq!(
        pill_hits(&view, cx, &stats_key),
        [(dot + stats_at..dot + stats_at + 6, false)]
    );
    assert_eq!(
        pill_hits(&view, cx, &detail_key),
        [(dash + detail_at..dash + detail_at + 6, false)]
    );
    assert_eq!(
        hits(&pre_wrap(&view, cx, &summary_key)),
        want(&summary, "tokens", None)
    );

    // Occurrence 1: stats is HL_CURRENT.
    find(&view, cx, "tokens", Some(&uuid), 1);
    assert_eq!(
        pill_hits(&view, cx, &label_key),
        [(label_at..label_at + 6, false)]
    );
    assert_eq!(
        pill_hits(&view, cx, &stats_key),
        [(dot + stats_at..dot + stats_at + 6, true)]
    );
    assert_eq!(
        pill_hits(&view, cx, &detail_key),
        [(dash + detail_at..dash + detail_at + 6, false)]
    );
    assert_eq!(
        hits(&pre_wrap(&view, cx, &summary_key)),
        want(&summary, "tokens", None)
    );
    let painted: Vec<(String, bool)> = cx
        .update(|_, cx| view.read(cx).painted_find_hits(cx))
        .into_iter()
        .filter(|h| h.message_uuid == uuid)
        .map(|h| (h.text, h.is_current))
        .collect();
    assert_eq!(
        painted,
        [
            ("tokens".into(), false),
            ("tokens".into(), true),
            ("tokens".into(), false),
            ("tokens".into(), false),
        ]
    );

    // Occurrence 2: detail is HL_CURRENT.
    find(&view, cx, "tokens", Some(&uuid), 2);
    assert_eq!(
        pill_hits(&view, cx, &detail_key),
        [(dash + detail_at..dash + detail_at + 6, true)]
    );
    assert_eq!(
        hits(&pre_wrap(&view, cx, &summary_key)),
        want(&summary, "tokens", None)
    );

    // Occurrence 3: summary is HL_CURRENT.
    find(&view, cx, "tokens", Some(&uuid), 3);
    assert_eq!(
        pill_hits(&view, cx, &label_key),
        [(label_at..label_at + 6, false)]
    );
    assert_eq!(
        pill_hits(&view, cx, &stats_key),
        [(dot + stats_at..dot + stats_at + 6, false)]
    );
    assert_eq!(
        pill_hits(&view, cx, &detail_key),
        [(dash + detail_at..dash + detail_at + 6, false)]
    );
    assert_eq!(
        hits(&pre_wrap(&view, cx, &summary_key)),
        want(&summary, "tokens", Some(0))
    );

    // Clear (Esc / None): every pill part and summary clears.
    clear_find(&view, cx);
    assert!(pill_hits(&view, cx, &label_key).is_empty());
    assert!(pill_hits(&view, cx, &stats_key).is_empty());
    assert!(pill_hits(&view, cx, &detail_key).is_empty());
    assert!(hits(&pre_wrap(&view, cx, &summary_key)).is_empty());
    assert!(
        cx.update(|_, cx| view.read(cx).painted_find_hits(cx))
            .is_empty()
    );
}

/// The other pills' counted one-line texts (`Reset`, `HookFailure`,
/// `Refusal`, `RateLimit`) paint `HL_ALL` / `HL_CURRENT` in occurrence
/// order and clear on Esc (`None`).
#[test]
fn other_pills_one_line_texts_paint_and_advance_current() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go.");
    s.text("msg_1", "Done.");
    s.result();
    let mut state = fixture::replay("s", &s.lines());
    let after = state.messages.last().unwrap().uuid.clone();
    let entry = |uuid: &str, kind: &str, label: &str, detail: Option<&str>| -> SystemEntry {
        serde_json::from_value(json!({
            "uuid": uuid,
            "afterMessageUuid": after,
            "kind": kind,
            "label": label,
            "detail": detail,
        }))
        .expect("valid system entry")
    };
    state.system_entries.push(entry(
        "sys-reset",
        "conversation_reset",
        "Reset needle",
        Some("needle detail"),
    ));
    state.system_entries.push(
        serde_json::from_value(json!({
            "uuid": "sys-hook",
            "afterMessageUuid": after,
            "kind": "hook_response",
            "label": "Hook needle",
            "detail": "needle stderr",
            "hookFailed": true,
        }))
        .expect("valid hook failure entry"),
    );
    state.system_entries.push(entry(
        "sys-refusal",
        "model_refusal",
        "Refusal needle",
        Some("needle reason"),
    ));
    state.system_entries.push(
        serde_json::from_value(json!({
            "uuid": "sys-rl",
            "afterMessageUuid": after,
            "kind": "rate_limit",
            "label": "Rate needle headline",
            "rateLimit": {
                "status": "rejected",
                "utilization": 1.0,
            },
        }))
        .expect("valid rate limit entry"),
    );

    let mut app = app();
    let (view, cx) = open_source(&mut app, Arc::new(Fixed(Mutex::new(state))));
    let dash = "— ".len();
    let rows = rows(&view, cx);
    let (_, rl_pill) = system(&rows, |p| matches!(p, Pill::RateLimit { .. }));
    let Pill::RateLimit { headline, .. } = rl_pill else {
        unreachable!()
    };
    let rl_headline = headline.clone();
    let rl_at = rl_headline
        .to_lowercase()
        .find("limit")
        .expect("rate limit headline contains 'limit'");

    // Advance occurrence across Reset label (occ 0) and detail (occ 1).
    find(&view, cx, "needle", Some("sys-reset"), 1);
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-reset/label"),
        [(6..12, false)]
    );
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-reset/detail"),
        [(dash..dash + 6, true)]
    );
    // HookFailure and Refusal paint HL_ALL when not current.
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-hook/label"),
        [(5..11, false)]
    );
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-hook/detail"),
        [(dash..dash + 6, false)]
    );
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-refusal/label"),
        [(8..14, false)]
    );
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-refusal/detail"),
        [(0..6, false)]
    );

    // Current on Refusal's detail (occ 1).
    find(&view, cx, "needle", Some("sys-refusal"), 1);
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-refusal/label"),
        [(8..14, false)]
    );
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-refusal/detail"),
        [(0..6, true)]
    );

    // RateLimit's headline paints HL_ALL when another row is current, and HL_CURRENT when current.
    find(&view, cx, "limit", None, 0);
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-rl/headline"),
        [(rl_at..rl_at + 5, false)]
    );
    find(&view, cx, "limit", Some("sys-rl"), 0);
    assert_eq!(
        pill_hits(&view, cx, "pill:sys-rl/headline"),
        [(rl_at..rl_at + 5, true)]
    );

    // Clear (Esc / None): every pill clears.
    clear_find(&view, cx);
    for key in [
        "pill:sys-reset/label",
        "pill:sys-reset/detail",
        "pill:sys-hook/label",
        "pill:sys-hook/detail",
        "pill:sys-refusal/label",
        "pill:sys-refusal/detail",
        "pill:sys-rl/headline",
    ] {
        assert!(pill_hits(&view, cx, key).is_empty(), "{key} cleared");
    }
}

// ------------- U36c2t: lockstep count, collapsed boxes, replies ------------

/// A closed reminder's body and a closed compaction's summary are not counted
/// in `searchable_rows` or `painted_find_hits`; the compaction's "show summary"
/// button IS counted and highlighted, and opening either includes its body.
#[test]
fn closed_reminder_and_compaction_exclude_hidden_body_and_count_show_summary() {
    let mut app = app();
    let (view, cx) = open(&mut app, &compaction("A summary with summary words."));
    let rows = rows(&view, cx);
    let (uuid, _) = system(&rows, |p| matches!(p, Pill::Compaction { .. }));
    let uuid = uuid.to_owned();

    // Closed: only "show summary" button matches "summary" (not the hidden body).
    find(&view, cx, "summary", Some(&uuid), 0);
    let closed_hits: Vec<(String, bool)> = cx
        .update(|_, cx| view.read(cx).painted_find_hits(cx))
        .into_iter()
        .filter(|h| h.message_uuid == uuid)
        .map(|h| (h.text, h.is_current))
        .collect();
    assert_eq!(closed_hits, [("summary".into(), true)]);
    let prefix = "▸ ".len();
    assert_eq!(
        pill_hits(&view, cx, &format!("pill:{uuid}/toggle")),
        [(prefix + 5..prefix + 12, true)]
    );

    // Open: "hide summary" is occ 0, then the two "summary" in the body are occ 1 & 2.
    toggle(&view, cx, format!("pill:{uuid}"));
    find(&view, cx, "summary", Some(&uuid), 1);
    let open_hits: Vec<(String, bool)> = cx
        .update(|_, cx| view.read(cx).painted_find_hits(cx))
        .into_iter()
        .filter(|h| h.message_uuid == uuid)
        .map(|h| (h.text, h.is_current))
        .collect();
    assert_eq!(
        open_hits,
        [
            ("summary".into(), false),
            ("summary".into(), true),
            ("summary".into(), false),
        ]
    );
    let open_prefix = "▾ ".len();
    assert_eq!(
        pill_hits(&view, cx, &format!("pill:{uuid}/toggle")),
        [(open_prefix + 5..open_prefix + 12, false)]
    );
}

/// An assistant row with a tool call (header name + `<pre>`s) and a closed
/// thinking block before a markdown reply keeps `row_occ` in exact lockstep:
/// closed thinking doesn't shift the reply, tool name & `<pre>`s advance into
/// the reply, and markdown syntax (`**`, `[label](url)`) doesn't drift counts.
#[test]
fn assistant_tool_and_thinking_advance_current_into_reply_without_drift() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Go.");
    s.event(json!({
        "type": "sdk",
        "message": {
            "type": "assistant",
            "uuid": "asst-combo",
            "parent_tool_use_id": null,
            "message": {
                "model": "claude-sonnet-4-6",
                "content": [
                    { "type": "thinking", "thinking": "Bash thinking note" },
                    { "type": "tool_use", "id": "toolu_c1", "name": "Bash", "input": { "command": "echo Bash" } },
                    { "type": "text", "text": "Done with **Bash** and [docs](https://example.com/Bash)." }
                ],
                "usage": { "input_tokens": 10, "output_tokens": 10 }
            }
        }
    }));
    s.tool_result("toolu_c1", "Bash output", false);
    s.result();

    let mut app = app();
    let (view, cx) = open(&mut app, &s.lines());

    // Thinking is closed, tool card is collapsed:
    // occ 0 = tool header "Bash", occ 1 = reply's rendered "Bash" (URL not counted!).
    find(&view, cx, "bash", Some("asst-combo"), 1);
    let hits_closed: Vec<(String, bool)> = cx
        .update(|_, cx| view.read(cx).painted_find_hits(cx))
        .into_iter()
        .filter(|h| h.message_uuid == "asst-combo")
        .map(|h| (h.text, h.is_current))
        .collect();
    assert_eq!(hits_closed, [("Bash".into(), false), ("Bash".into(), true)]);
    // The markdown block's own painted highlight has its single "Bash" as current.
    let md_hl = cx
        .update(|_, cx| {
            view.read(cx)
                .painted_markdown_highlights("t:asst-combo:2")
                .map(ToOwned::to_owned)
        })
        .expect("reply markdown highlights");
    assert_eq!(md_hl.len(), 1);
    assert!(md_hl[0].1, "reply Bash must be HL_CURRENT");

    // Raw markdown markers "**" must not match rendered text.
    find(&view, cx, "**", Some("asst-combo"), 0);
    assert!(
        cx.update(|_, cx| view.read(cx).painted_find_hits(cx))
            .is_empty()
    );

    // Open the tool card: occ 0 = header "Bash", occ 1 = input "Bash",
    // occ 2 = result "Bash", occ 3 = reply "Bash".
    click(cx, "tool-toggle:Bash");
    find(&view, cx, "bash", Some("asst-combo"), 3);
    let hits_open: Vec<(String, bool)> = cx
        .update(|_, cx| view.read(cx).painted_find_hits(cx))
        .into_iter()
        .filter(|h| h.message_uuid == "asst-combo")
        .map(|h| (h.text, h.is_current))
        .collect();
    assert_eq!(
        hits_open,
        [
            ("Bash".into(), false),
            ("Bash".into(), false),
            ("Bash".into(), false),
            ("Bash".into(), true),
        ]
    );
    let md_hl = cx
        .update(|_, cx| {
            view.read(cx)
                .painted_markdown_highlights("t:asst-combo:2")
                .map(ToOwned::to_owned)
        })
        .expect("reply markdown highlights after opening tool");
    assert_eq!(md_hl.len(), 1);
    assert!(md_hl[0].1, "reply Bash is occ 3 after opening tool");
}

/// GF73: a click closes a card the find bar opened, and it stays closed; the
/// next match opens it, and the end of the search closes it.
#[test]
fn a_click_closes_a_card_the_find_bar_opened() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user("edit it");
    s.tool(
        "msg_a",
        "toolu_e",
        "Edit",
        json!({"file_path": "/a.rs", "old_string": "let x = 1;", "new_string": "let needle = 2;"}),
    );
    s.replay_done();
    let (view, cx) = open(&mut app, &s.lines());
    let card = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            view.read(cx)
                .transcript()
                .rows
                .iter()
                .find_map(|r| match r {
                    Row::Assistant(a) => a.blocks.iter().find_map(|b| match b {
                        AssistantBlock::Tool(t) => match &t.card {
                            Card::Call(c) => Some((c.key.clone(), c.open)),
                            _ => None,
                        },
                        _ => None,
                    }),
                    _ => None,
                })
                .expect("the card")
        })
    };
    let find = |q: Option<&str>, cx: &mut VisualTestContext| {
        let f = q.map(|q| FindHighlight::literal(q, false, None, 0));
        view.update(cx, |v, cx| v.set_find_highlight(f, cx));
        settle(cx);
    };
    let (key, open) = card(cx);
    assert!(!open);
    let toggle = |cx: &mut VisualTestContext| {
        view.update(cx, |v, cx| v.toggle(key.clone(), cx));
        settle(cx);
    };
    find(Some("needle"), cx);
    assert!(card(cx).1);
    toggle(cx);
    assert!(!card(cx).1, "closed by the click");
    find(Some("needl"), cx);
    assert!(!card(cx).1, "still the same match");
    find(Some("nothing here"), cx);
    find(Some("needle"), cx);
    assert!(card(cx).1, "a new match");
    find(None, cx);
    assert!(!card(cx).1);
    // One open before the search closes and opens on its own.
    toggle(cx);
    find(Some("needle"), cx);
    toggle(cx);
    assert!(!card(cx).1);
    toggle(cx);
    find(None, cx);
    assert!(card(cx).1, "as it was");
}

/// GF113: steps to match `occ` of "needle" in `uuid` as the find bar does,
/// and checks that it is drawn where it can be seen.
#[track_caller]
fn step_to(view: &Entity<TranscriptView>, uuid: &str, occ: usize, cx: &mut VisualTestContext) {
    view.update(cx, |v, cx| {
        v.jump_to_row_uuid(uuid, cx);
        let f = FindHighlight::literal("needle", false, Some(uuid.to_owned()), occ);
        v.set_find_highlight(Some(f), cx);
    });
    // Only the frames the view asks for.
    cx.run_until_parked();
    let hit = cx.read(|cx| view.read(cx).found()).expect("a place");
    let (b, clip) = (hit.bounds, hit.clip);
    assert!(
        b.top() >= clip.top() && b.bottom() <= clip.bottom(),
        "match {occ}: {b:?} in {clip:?}"
    );
    assert!(
        b.left() >= clip.left() && b.right() <= clip.right() + px(0.5),
        "match {occ}: {b:?} in {clip:?}"
    );
    assert!(b.size.height < px(40.), "a line: {b:?}");
}

fn uuids(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        let rows = view.read(cx).searchable_rows(cx);
        rows.into_iter().map(|r| r.uuid).collect()
    })
}

#[test]
fn each_step_through_a_long_reply_shows_its_match() {
    let mut app = app();
    let filler = "A paragraph of filler text.\n\n".repeat(40);
    let code = format!(
        "```\n{}{} needle\n```\n\n",
        "a line\n".repeat(60),
        "x".repeat(900)
    );
    let text =
        format!("first needle\n\n{filler}second needle\n\n{filler}{code}{filler}last needle");
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user("go");
    s.text("msg_a", &text);
    s.replay_done();
    let (view, cx) = open(&mut app, &s.lines());
    let uuid = uuids(&view, cx).pop().unwrap();
    for occ in [0, 1, 2, 3, 1, 0] {
        step_to(&view, &uuid, occ, cx);
        let top = cx.read(|cx| view.read(cx).found().unwrap().bounds.top());
        // The stuck prompt covers the list's top.
        if occ > 0 {
            let prompt = bounds(cx, "sticky-prompt");
            assert!(top >= prompt.bottom(), "match {occ}");
        }
    }
}

#[test]
fn a_match_deep_in_a_box_scrolls_the_box_on_both_axes() {
    let mut app = app();
    let lines = "a line\n".repeat(80);
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user("go");
    s.text("msg_a", "a needle before the box");
    s.tool(
        "msg_a",
        "toolu_w",
        "Write",
        json!({"file_path": "/a.txt", "content": format!("{lines}needle\n{lines}")}),
    );
    s.tool("msg_a", "toolu_b", "Bash", json!({"command": "x"}));
    let wide = "x".repeat(900);
    s.tool_result(
        "toolu_b",
        &format!("{lines}{wide} needle {wide}\n{lines}"),
        false,
    );
    s.replay_done();
    let (view, cx) = open(&mut app, &s.lines());
    let keys: Vec<String> = cx.read(|cx| {
        (view.read(cx).transcript().rows.iter())
            .filter_map(|r| match r {
                Row::Assistant(a) => Some(a.blocks.iter().filter_map(|b| match b {
                    AssistantBlock::Tool(t) => Some(t.card.key().to_owned()),
                    _ => None,
                })),
                _ => None,
            })
            .flatten()
            .collect()
    });
    view.update(cx, |v, cx| v.toggle(keys[1].clone(), cx));
    settle(cx);
    let uuid = uuids(&view, cx).pop().unwrap();
    for occ in [1, 2, 0, 2, 1] {
        step_to(&view, &uuid, occ, cx);
    }
}

#[test]
fn a_match_deep_in_a_tall_prompt_shows_in_the_flow_and_stuck() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user(&format!("{}a needle here", "a prompt line\n\n".repeat(80)));
    s.text("msg_a", &"A paragraph of filler text.\n\n".repeat(80));
    s.replay_done();
    let (view, cx) = open(&mut app, &s.lines());
    let uuid = uuids(&view, cx).remove(0);
    assert!(cx.debug_bounds("sticky-prompt").is_some());
    step_to(&view, &uuid, 0, cx);
    // Back in the flow, scrolled off its match again.
    view.update(cx, |v, cx| v.jump_to_message(&uuid, cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("sticky-prompt").is_none());
    step_to(&view, &uuid, 0, cx);
}

/// A match that isn't drawn is given up, not kept for a later draw.
#[test]
fn a_jump_with_no_match_drawn_ends() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready();
    s.user("go");
    s.text("msg_a", &format!("needle\n\n{}", "filler\n\n".repeat(200)));
    s.replay_done();
    let (view, cx) = open(&mut app, &s.lines());
    let uuid = uuids(&view, cx).pop().unwrap();
    view.update(cx, |v, cx| v.jump_to_row_uuid(&uuid, cx));
    cx.run_until_parked();
    let f = FindHighlight::literal("needle", false, Some(uuid), 0);
    view.update(cx, |v, cx| v.set_find_highlight(Some(f), cx));
    settle(cx);
    assert!(cx.read(|cx| view.read(cx).found()).is_none());
}
