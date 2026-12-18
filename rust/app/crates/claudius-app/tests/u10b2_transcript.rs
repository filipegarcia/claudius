//! U10b2 shell integration tests:
//! - In-session `TranscriptSearch`: `Cmd+F` opens the find bar over the chat
//!   transcript, typing finds matches and jumps/highlights the matched row in
//!   `TranscriptView`, `Cmd+G` / `Cmd+Shift+G` step matches with wrap-around,
//!   and `Escape` closes the bar and clears the highlight.
//! - Modal `TranscriptViewer`: `open_named_overlay("transcript")` and
//!   `open_transcript_viewer` mount `TranscriptViewerOverlayView` inside the
//!   shell's overlay host, filter by role & query, export, and close on `Escape`.
//!
//! macOS (CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::overlays::{OverlayKind, extract_search_entries};
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_overlays::transcript_viewer::{RoleFilter, TranscriptViewerModel};
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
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

fn open(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    settle(cx);
    (shell, cx)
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
fn cmd_f_opens_transcript_search_jumps_highlights_and_escape_closes() {
    let mut app = app();
    let (shell, cx) = open(&mut app);

    let (tab, entries) = cx.read(|cx| {
        let s = shell.read(cx);
        let tab = s.chat_tab().expect("active chat tab");
        let tv = s.chat_view(&tab).expect("mounted transcript view");
        (tab, extract_search_entries(tv.read(cx)))
    });
    assert!(
        !entries.is_empty(),
        "fixture chat should have searchable transcript entries"
    );
    // Pick a common 2+ char word from the first entry.
    let needle = entries[0]
        .text
        .split_whitespace()
        .find(|w| w.len() >= 3 && w.chars().all(char::is_alphanumeric))
        .expect("a word in the first entry")
        .to_owned();

    assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));

    // Cmd+F opens the in-session find bar on the chat route.
    cx.simulate_keystrokes("cmd-f");
    settle(cx);
    assert!(cx.read(|cx| shell.read(cx).transcript_search_open()));
    assert!(shown(cx, "transcript-find"));

    let search = cx.read(|cx| shell.read(cx).transcript_search_view().unwrap());
    cx.update(|window, cx| search.update(cx, |v, cx| v.set_query(&needle, window, cx)));
    settle(cx);

    let (count, first_uuid) = cx.read(|cx| {
        let m = search.read(cx).model();
        (m.count(), m.current_message_uuid().map(str::to_owned))
    });
    assert!(count >= 1, "expected at least one match for {needle:?}");
    let first_uuid = first_uuid.expect("current match uuid");

    // The chat TranscriptView highlights the matched message uuid.
    let highlighted = cx.read(|cx| {
        shell
            .read(cx)
            .chat_view(&tab)
            .unwrap()
            .read(cx)
            .search_highlight()
            .map(str::to_owned)
    });
    assert_eq!(highlighted.as_deref(), Some(first_uuid.as_str()));

    // Cmd+G steps next (wrapping if count == 1) and Cmd+Shift+G steps back.
    cx.simulate_keystrokes("cmd-g");
    settle(cx);
    cx.simulate_keystrokes("cmd-shift-g");
    settle(cx);
    cx.read(|cx| {
        assert_eq!(search.read(cx).model().current_index(), Some(0));
    });

    // Escape closes the find bar and clears the highlight.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!cx.read(|cx| shell.read(cx).transcript_search_open()));
    assert!(!shown(cx, "transcript-find"));
    let highlighted_after = cx.read(|cx| {
        shell
            .read(cx)
            .chat_view(&tab)
            .unwrap()
            .read(cx)
            .search_highlight()
            .map(str::to_owned)
    });
    assert_eq!(highlighted_after, None);
}

#[test]
fn transcript_viewer_overlay_opens_filters_exports_and_closes_in_shell() {
    let mut app = app();
    let (shell, cx) = open(&mut app);

    // Opening by name ("transcript") mounts TranscriptViewer over the active chat.
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            assert!(s.open_named_overlay("transcript", window, cx))
        })
    });
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::TranscriptViewer)
    );
    assert!(shown(cx, "transcript-viewer"));

    // Escape closes it.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);

    // Open with explicit fixture JSON messages and test filter + export + close.
    let fixture = vec![
        json!({ "type": "user", "uuid": "u1", "message": { "content": "Build the feature" } }),
        json!({
            "type": "assistant",
            "uuid": "a1",
            "message": { "content": [{ "type": "text", "text": "Feature implemented." }] }
        }),
        json!({ "type": "system", "subtype": "api_error", "uuid": "s1" }),
    ];
    let model =
        TranscriptViewerModel::from_json_messages(Some("sess9999aaaa".into()), "Test", &fixture);
    cx.update(|window, cx| shell.update(cx, |s, cx| s.open_transcript_viewer(model, window, cx)));
    settle(cx);

    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::TranscriptViewer)
    );
    assert!(shown(cx, "transcript-viewer-user"));
    assert!(shown(cx, "transcript-viewer-assistant"));
    assert!(shown(cx, "transcript-viewer-system"));

    // Role filter -> Assistant only.
    click(cx, "transcript-viewer-role-assistant");
    cx.read(|cx| {
        let v = shell.read(cx).transcript_viewer().unwrap();
        assert_eq!(v.read(cx).model().role_filter(), RoleFilter::Assistant);
        assert_eq!(v.read(cx).model().filtered_rows().len(), 1);
    });
    assert!(!shown(cx, "transcript-viewer-user"));
    assert!(shown(cx, "transcript-viewer-assistant"));

    // Export emits to shell.
    click(cx, "transcript-viewer-export");
    cx.read(|cx| {
        let (filename, content) = shell
            .read(cx)
            .last_transcript_export()
            .expect("export recorded");
        assert_eq!(filename, "transcript-sess9999.jsonl");
        assert!(content.contains("Build the feature"));
    });

    // Escape closes.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
}
