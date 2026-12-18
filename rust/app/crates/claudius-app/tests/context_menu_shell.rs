//! The right-click menu's handlers (U18c) in the headless shell over the
//! bundled fixture: `claudius_app::init` registers them, so the items the
//! OS menu dispatches (`Window::dispatch_action`) copy and open; and, now
//! that the shell handles the chat moves (U18c2), the selection menu is
//! the TS's whole (U18c2a). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_context_menu::native::{CopyText, OpenLink};
use claudius_context_menu::rules::{Target, build};
use claudius_gpui_theme::ThemeName;
use gpui::{Action, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;

fn open(app: &mut TestAppContext) -> &mut VisualTestContext {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (_, cx) = app.add_window_view(|window, cx| {
        Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(800.)));
    settle(cx);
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

fn pick(cx: &mut VisualTestContext, action: Box<dyn Action>) {
    cx.update(|window, cx| window.dispatch_action(action, cx));
    settle(cx);
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

#[test]
fn the_shell_copies_and_opens_what_the_menu_picks() {
    let mut app = app();
    let cx = open(&mut app);
    let href = "https://example.com/a?b=1&c=%22d%22";
    pick(
        cx,
        Box::new(CopyText {
            text: href.to_owned(),
        }),
    );
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard())
            .and_then(|c| c.text())
            .as_deref(),
        Some(href)
    );
    assert_eq!(cx.opened_url(), None);
    pick(
        cx,
        Box::new(OpenLink {
            url: href.to_owned(),
        }),
    );
    assert_eq!(cx.opened_url().as_deref(), Some(href));
}

#[test]
fn the_app_offers_the_chat_moves_it_now_handles() {
    // `buildContextMenuTemplate`'s selection items, all of them
    // (electron/ipc/context-menu.ts:186-240, Reload and Inspect Element
    // dropped): the shell handles "Start New Chat With …" and Quick Actions
    // (`StartNewChatWithText`) and "Append Selection to Current Chat"
    // (`AppendToComposer`) since U18c2.
    let mut app = app();
    let cx = open(&mut app);
    let host = cx.update(|_, cx| claudius_context_menu::native::host(cx));
    let labels: Vec<String> = build(&Target::selection("abc"), host)
        .iter()
        .map(|e| e.label().to_owned())
        .collect();
    assert_eq!(
        labels,
        [
            "Copy",
            "Select All",
            "",
            "Start New Chat With \"abc\"",
            "Append Selection to Current Chat",
            "Copy as Quoted Markdown",
            "Quick Actions",
            "Search Web For Selection"
        ]
    );
}
