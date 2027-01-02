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
    let link = drawn(
        "See `日本語.md` and [the notes](docs/日本語.md).",
        "inline-code-link:日本語.md",
    );
    assert!(link.is_some_and(|b| b.size.width > px(0.)), "{link:?}");
}

/// GF277: a link to a file outside the workspace opens nothing, so it is
/// drawn as its text, its title saying where it points.
#[test]
fn a_link_outside_the_workspace_is_plain_text() {
    let text =
        "See [the log](file:///var/log/x.log), [`x`](file:///var/x) and [a](file:///repo/a.md).";
    for plain in ["the log", "x"] {
        let drawn = drawn(text, &format!("markdown-local-link-outside:{plain}"));
        assert!(drawn.is_some_and(|b| b.size.width > px(0.)), "{plain}");
    }
    assert!(drawn(text, "markdown-local-link-outside:a").is_none());
}

/// GF277: the same for a reference link, wherever its definition is.
#[test]
fn a_reference_link_outside_the_workspace_is_plain_text() {
    let text = "See [the log][l], [x] and [a].\n\nMore.\n\n[l]: file:///var/log/x.log\n[x]: file:///var/x\n[a]: file:///repo/a.md";
    for plain in ["the log", "x"] {
        let drawn = drawn(text, &format!("markdown-local-link-outside:{plain}"));
        assert!(drawn.is_some_and(|b| b.size.width > px(0.)), "{plain}");
    }
    assert!(drawn(text, "markdown-local-link-outside:a").is_none());
}

/// GF277: without a workspace no file link opens, and no path links.
#[test]
fn a_file_link_in_a_chat_without_a_workspace_is_plain_text() {
    let text = "See [a](file:///repo/a.md), [b][b] and `src/c.rs`.\n\n[b]: file:///repo/b.md";
    for plain in ["a", "b"] {
        let id = format!("markdown-local-link-outside:{plain}");
        assert!(drawn_in(None, text, &id).is_some(), "{plain}");
    }
    assert!(drawn_in(None, text, "inline-code-link:src/c.rs").is_none());
}

/// Where a reply of `text` draws the element `id`.
fn drawn(text: &str, id: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    let workspace = FileLink {
        workspace_id: "ws1".into(),
        cwd: "/repo".into(),
    };
    drawn_in(Some(workspace), text, id)
}

fn drawn_in(
    workspace: Option<FileLink>,
    text: &str,
    id: &str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Where are the notes?");
    s.text("msg_1", text);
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
        v.set_file_link(workspace, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(600.)));
    settle(cx);

    assert!(cx.debug_bounds("markdown-plain-fallback").is_none());
    cx.update(|window, _| {
        probe::all(window)
            .into_iter()
            .find(|n| n.path.last().is_some_and(|last| last == id))
            .and_then(|n| n.bounds)
    })
}
