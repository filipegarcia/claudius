//! U10b2 views on screen: [`TranscriptSearchView`] (plain + regex + case
//! toggles, invalid regex handling, next/prev wrap, jump targets, Escape
//! closes) and [`TranscriptViewerOverlayView`] (rendering fixture transcript
//! rows, role + text filtering, Raw/Pretty toggle, disclosure expansion,
//! Copy/Export, Escape closes). macOS (CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_overlays::transcript_search::SearchEntry;
use claudius_overlays::transcript_viewer::{RoleFilter, TranscriptViewerModel};
use claudius_overlays::{
    TranscriptSearchEvent, TranscriptSearchView, TranscriptViewerEvent, TranscriptViewerOverlayView,
};
use gpui::{Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
    cx.debug_bounds(sel(s)).is_some()
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let b = cx
        .debug_bounds(sel(s))
        .unwrap_or_else(|| panic!("{s} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

#[test]
fn transcript_search_view_plain_regex_case_wrap_jump_and_escape() {
    claudius_a11y::probe::enable();
    let mut app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    let entries = vec![
        SearchEntry::new("m1", "user", "Alpha beta alpha"),
        SearchEntry::new("m2", "assistant", "ALPHA error 404"),
        SearchEntry::new("m3", "user", "Check error 500"),
    ];
    let (view, cx) = app.add_window_view(move |window, cx| {
        TranscriptSearchView::new(entries, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1000.), px(200.)));

    let closed = Rc::new(Cell::new(0u32));
    let jumped: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let c = closed.clone();
    let j = jumped.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &TranscriptSearchEvent, _| match ev {
            TranscriptSearchEvent::Close => c.set(c.get() + 1),
            TranscriptSearchEvent::JumpTo { message_uuid } => {
                j.borrow_mut().push(message_uuid.clone());
            }
            TranscriptSearchEvent::QueryChanged { .. } => {}
        })
        .detach();
    });
    settle(cx);

    assert!(shown(cx, "transcript-find"));
    assert!(shown(cx, "transcript-find-input"));

    // Plain case-insensitive search: 3 matches ("Alpha", "alpha", "ALPHA").
    cx.update(|window, cx| view.update(cx, |v, cx| v.set_query("alpha", window, cx)));
    settle(cx);
    cx.read(|cx| {
        let m = view.read(cx).model();
        assert_eq!(m.count(), 3);
        assert_eq!(m.status_text(), "1 of 3 matches");
        assert_eq!(m.current_message_uuid(), Some("m1"));
    });
    assert_eq!(jumped.borrow().last().map(String::as_str), Some("m1"));
    // The count is spoken (`aria-live="polite"`): its value (GF927).
    let count = cx
        .update(|window, _| claudius_a11y::probe::find(window, "transcript-find-count"))
        .expect("the count");
    assert_eq!(count.value(), Some("1 of 3 matches"));
    assert_eq!(count.live(), Some(claudius_a11y::Live::Polite));

    // Prev wraps around to last match (m2).
    click(cx, "transcript-find-prev");
    cx.read(|cx| {
        let m = view.read(cx).model();
        assert_eq!(m.current_index(), Some(2));
        assert_eq!(m.current_message_uuid(), Some("m2"));
    });
    assert_eq!(jumped.borrow().last().map(String::as_str), Some("m2"));

    // Next wraps around back to index 0 (m1).
    click(cx, "transcript-find-next");
    cx.read(|cx| {
        let m = view.read(cx).model();
        assert_eq!(m.current_index(), Some(0));
        assert_eq!(m.current_message_uuid(), Some("m1"));
    });

    // Case-sensitive toggle: only "alpha" in m1 matches.
    click(cx, "transcript-find-match-case");
    cx.read(|cx| {
        let m = view.read(cx).model();
        assert!(m.match_case());
        assert_eq!(m.count(), 1);
        assert_eq!(m.status_text(), "1 of 1 match");
    });

    // Regex toggle + valid pattern + invalid pattern.
    click(cx, "transcript-find-regex");
    cx.update(|window, cx| view.update(cx, |v, cx| v.set_query(r"error \d{3}", window, cx)));
    settle(cx);
    cx.read(|cx| {
        let m = view.read(cx).model();
        assert!(m.use_regex());
        assert_eq!(m.count(), 2);
        assert_eq!(m.matches()[0].message_uuid, "m2");
        assert_eq!(m.matches()[1].message_uuid, "m3");
    });

    cx.update(|window, cx| view.update(cx, |v, cx| v.set_query("[bad", window, cx)));
    settle(cx);
    cx.read(|cx| {
        let m = view.read(cx).model();
        assert!(m.regex_error().is_some());
        assert_eq!(m.count(), 0);
        assert_eq!(m.status_text(), "Invalid regex");
    });

    // Escape closes the find bar.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(closed.get(), 1);
}

#[test]
fn transcript_search_view_with_initial_seeds_input_match_case_and_matches() {
    let mut app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    let entries = vec![
        SearchEntry::new("m1", "user", "Alpha beta alpha"),
        SearchEntry::new("m2", "assistant", "ALPHA error 404"),
    ];
    let (view, cx) = app.add_window_view(move |window, cx| {
        TranscriptSearchView::with_initial(entries, "alpha", true, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1000.), px(200.)));
    settle(cx);

    cx.update(|window, cx| {
        let v = view.read(cx);
        assert_eq!(v.input_value(cx), "alpha");
        let m = v.model();
        assert_eq!(m.query(), "alpha");
        assert!(m.match_case());
        assert_eq!(m.count(), 1);
        assert_eq!(m.status_text(), "1 of 1 match");
        assert_eq!(m.current_message_uuid(), Some("m1"));
        assert!(v.focus(cx).is_focused(window));
    });
    // `spellCheck={false}` (TranscriptSearch.tsx:275, U18c1b).
    assert!(!cx.update(|_, cx| view.read(cx).input_spellcheck(cx)));
}

#[test]
fn transcript_viewer_overlay_renders_filters_toggles_and_closes() {
    let mut app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    let messages = vec![
        json!({ "type": "user", "uuid": "u1", "message": { "content": "Hello Claude" } }),
        json!({
            "type": "assistant",
            "uuid": "a1",
            "message": {
                "content": [
                    { "type": "thinking", "thinking": "Thinking quietly." },
                    { "type": "text", "text": "Hello human!" },
                    { "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } }
                ]
            }
        }),
        json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "c1",
            "compactBoundary": { "preTokens": 50000, "postTokens": 12000 }
        }),
        json!({
            "type": "user",
            "uuid": "c1_sum",
            "isCompactSummary": true,
            "message": { "content": "This session is being continued from a previous conversation. Summary." }
        }),
    ];
    let model = TranscriptViewerModel::from_json_messages(
        Some("sess12345678".into()),
        "Demo session",
        &messages,
    );
    let (view, cx) = app.add_window_view(move |window, cx| {
        TranscriptViewerOverlayView::new(model, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(900.)));

    let closed = Rc::new(Cell::new(0u32));
    let copied = Rc::new(RefCell::new(None::<String>));
    let exported = Rc::new(RefCell::new(None::<(String, String)>));
    let c = closed.clone();
    let cp = copied.clone();
    let ex = exported.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, ev: &TranscriptViewerEvent, _| match ev {
            TranscriptViewerEvent::Close => c.set(c.get() + 1),
            TranscriptViewerEvent::Copy(t) => *cp.borrow_mut() = Some(t.clone()),
            TranscriptViewerEvent::Export { filename, content } => {
                *ex.borrow_mut() = Some((filename.clone(), content.clone()));
            }
        })
        .detach();
    });
    settle(cx);

    assert!(shown(cx, "transcript-viewer"));
    assert!(shown(cx, "transcript-viewer-user"));
    assert!(shown(cx, "transcript-viewer-assistant"));
    assert!(shown(cx, "transcript-viewer-compaction"));

    // Filter by role: User only.
    click(cx, "transcript-viewer-role-user");
    cx.read(|cx| {
        let m = view.read(cx).model();
        assert_eq!(m.role_filter(), RoleFilter::User);
        assert_eq!(m.filtered_rows().len(), 1);
    });
    assert!(shown(cx, "transcript-viewer-user"));
    assert!(!shown(cx, "transcript-viewer-assistant"));

    // Back to All, then text filter.
    click(cx, "transcript-viewer-role-all");
    cx.update(|window, cx| view.update(cx, |v, cx| v.set_query("human", window, cx)));
    settle(cx);
    cx.read(|cx| assert_eq!(view.read(cx).model().filtered_rows().len(), 1));
    assert!(shown(cx, "transcript-viewer-assistant"));
    assert!(!shown(cx, "transcript-viewer-user"));

    // Clear filter, toggle Raw view.
    cx.update(|window, cx| view.update(cx, |v, cx| v.set_query("", window, cx)));
    settle(cx);
    click(cx, "transcript-viewer-raw");
    assert!(shown(cx, "transcript-viewer-raw-body"));
    click(cx, "transcript-viewer-raw");
    assert!(!shown(cx, "transcript-viewer-raw-body"));

    // Copy & Export events.
    click(cx, "transcript-viewer-copy");
    assert!(
        copied
            .borrow()
            .as_deref()
            .unwrap_or("")
            .contains("Hello Claude")
    );
    click(cx, "transcript-viewer-export");
    let exp = exported.borrow();
    assert_eq!(exp.as_ref().unwrap().0, "transcript-sess1234.jsonl");
    assert!(exp.as_ref().unwrap().1.contains("\"uuid\":\"u1\""));

    // Escape closes.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(closed.get(), 1);
}

/// GF886: with ten thousand messages a redraw builds only those near the
/// view; a shorter transcript is built whole.
#[test]
fn a_redraw_of_a_long_transcript_builds_the_rows_near_the_view() {
    let mut app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    let messages: Vec<_> = (0..10_000)
        .map(|i| {
            let content = json!([
                { "type": "text", "text": format!("Message {i}") },
                { "type": "thinking", "thinking": "Quietly." }
            ]);
            json!({ "type": "assistant", "uuid": format!("a{i}"), "message": { "content": content } })
        })
        .collect();
    let model = TranscriptViewerModel::from_json_messages(None, "Long", &messages);
    let (view, cx) = app.add_window_view(move |window, cx| {
        TranscriptViewerOverlayView::new(model, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(900.)));
    settle(cx);
    let redraws = |cx: &mut VisualTestContext| {
        let before = claudius_a11y::rows::built();
        for _ in 0..10 {
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        (claudius_a11y::rows::built() - before) / 10
    };
    let built = redraws(cx);
    eprintln!("10,000 messages: {built} rows a draw");
    assert!((5..100).contains(&built), "{built}");
    let body = cx.debug_bounds("transcript-viewer-body").unwrap();
    assert!(
        body.size.height > px(500.) && body.bottom() < px(900.),
        "{body:?}"
    );
    // A block opens in place, and the wheel reaches the later ones.
    click(cx, "transcript-viewer-thinking-2-1");
    cx.read(|cx| assert!(view.read(cx).model().is_expanded("thinking:2:a2:1")));
    cx.simulate_event(gpui::ScrollEvent {
        position: body.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-3_000.))),
        ..Default::default()
    });
    settle(cx);
    // The clicked one has the focus: it stays drawn, out of sight (GF627).
    let kept = cx.debug_bounds("transcript-viewer-thinking-2-1").unwrap();
    assert!(!body.intersects(&kept), "{kept:?} in {body:?}");
    assert!(!shown(cx, "transcript-viewer-thinking-3-1"));
    // A filter that leaves a few shows those.
    cx.update(|window, cx| view.update(cx, |v, cx| v.set_query("message 999", window, cx)));
    settle(cx);
    assert!(shown(cx, "transcript-viewer-thinking-999-1"));
    assert_eq!(redraws(cx), 11);
}

/// GF280: the "Loading older messages" icon shows while an older page loads,
/// also beside a match, and goes when it is there.
#[test]
fn the_find_bar_says_that_older_messages_load() {
    claudius_a11y::probe::enable();
    let mut app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    let entries = vec![SearchEntry::new("m1", "user", "Alpha")];
    let (view, cx) = app.add_window_view(move |window, cx| {
        TranscriptSearchView::with_initial(entries, "alpha", false, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1000.), px(200.)));
    settle(cx);
    assert!(!shown(cx, "transcript-find-loading"));
    view.update(cx, |v, cx| v.set_loading_older(true, cx));
    settle(cx);
    assert_eq!(cx.read(|cx| view.read(cx).model().count()), 1);
    assert!(shown(cx, "transcript-find-loading"));
    let icon = cx
        .update(|window, _| claudius_a11y::probe::find(window, "transcript-find-loading"))
        .expect("the icon is named");
    assert_eq!(icon.name(), Some("Loading older messages"));
    view.update(cx, |v, cx| v.set_loading_older(false, cx));
    settle(cx);
    assert!(!shown(cx, "transcript-find-loading"));
}
