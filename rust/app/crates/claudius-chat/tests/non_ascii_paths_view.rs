//! A reply naming a file in a non-ASCII script draws, with its link to the
//! Files page (`Markdown.tsx`'s `InlineCode` under `FileLinkProvider`).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_chat::TranscriptView;
use claudius_chat::cards::FileLink;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts};
use claudius_chat::script::Script;
use claudius_gpui_theme::ThemeName;
use gpui::{TestAppContext, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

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

#[test]
fn a_reply_naming_a_non_ascii_file_draws_its_link() {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Where are the notes?");
    s.text("msg_1", "See `日本語.md` and [the notes](docs/日本語.md).");
    let src = FixtureTranscripts::new();
    src.insert("s", &s.lines());
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);

    let mut app = TestAppContext::build_with_text_system(
        gpui::TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (_, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v.set_file_link(
            Some(FileLink {
                workspace_id: "ws1".into(),
                cwd: "/repo".into(),
            }),
            cx,
        );
        v
    });
    cx.simulate_resize(size(px(900.), px(600.)));
    settle(cx);

    assert!(cx.debug_bounds("markdown-plain-fallback").is_none());
    let link = cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .find(|n| {
                n.path
                    .last()
                    .is_some_and(|id| id == "inline-code-link:日本語.md")
            })
            .and_then(|n| n.bounds)
    });
    assert!(link.is_some_and(|b| b.size.width > px(0.)), "{link:?}");
}
