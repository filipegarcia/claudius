//! The composer's mount, headless (`TestAppContext`, CoreText): the
//! double-Escape clock starts with no Escape to pair with (U07m), and
//! leaving ChatSurface's page remounts PromptInput while a tab switch on
//! the page doesn't (U07n). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::model::Menu;
use claudius_composer::{ComposerTarget, ComposerView};
use claudius_gpui_theme::ThemeName;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const S1: &str = "remount-s1";
const S2: &str = "remount-s2";
const W1: &str = "wks_one";
const W2: &str = "wks_two";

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

fn fixture() -> Arc<FixtureComposer> {
    FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None)
}

/// The view on `W1`'s chat page, bound to `S1`, the box focused.
fn open<'a>(
    app: &'a mut TestAppContext,
    fx: &Arc<FixtureComposer>,
) -> (Entity<ComposerView>, &'a mut VisualTestContext) {
    let target: Arc<dyn ComposerTarget> = fx.clone();
    let (view, cx) =
        app.add_window_view(|window, cx| ComposerView::new(target, ThemeName::Dark, window, cx));
    cx.simulate_resize(size(px(900.), px(600.)));
    on_page(&view, cx, Some(W1), Some(S1));
    focus_box(&view, cx);
    (view, cx)
}

/// As the shell's `sync_composer`: the page, then the tab.
fn on_page(
    view: &Entity<ComposerView>,
    cx: &mut VisualTestContext,
    page: Option<&str>,
    tab: Option<&str>,
) {
    view.update_in(cx, |v, window, cx| {
        v.set_page(page, window, cx);
        v.set_session(tab, window, cx);
    });
    settle(cx);
}

fn focus_box(view: &Entity<ComposerView>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let f = gpui::Focusable::focus_handle(view.read(cx), cx);
        window.focus(&f, cx);
    });
    settle(cx);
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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    settle(cx);
}

fn typed(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    settle(cx);
}

fn text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).model().value().to_owned())
}

fn editor_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).editor().read(cx).value().to_string())
}

fn slash_hi(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> Option<usize> {
    cx.update(|_, cx| match view.read(cx).model().menu() {
        Some(Menu::Slash(m)) => Some(m.hi),
        _ => None,
    })
}

fn gets(fx: &FixtureComposer, suffix: &str) -> usize {
    fx.requests()
        .iter()
        .filter(|(m, url, _)| m == "GET" && url.ends_with(suffix))
        .count()
}

#[test]
fn an_escape_right_after_the_view_opens_is_not_a_double() {
    // U07m: `lastEscapeRef = useRef(0)` (PromptInput.tsx:420) on the
    // page's clock. The view's clock starts at its creation and the test's
    // never moves on its own: the first Escape is at 0 ms.
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "draft");
    keys(cx, "escape");
    assert_eq!(text(&view, cx), "draft", "the first Escape isn't a double");
    // Two within 500 ms are (:1451).
    keys(cx, "escape");
    assert_eq!(text(&view, cx), "");
    assert_eq!(editor_text(&view, cx), "");
    // 500 ms apart aren't.
    typed(cx, "again");
    keys(cx, "escape");
    cx.executor().advance_clock(Duration::from_millis(500));
    keys(cx, "escape");
    assert_eq!(text(&view, cx), "again");
    // Then 499 ms after the last one, it pairs.
    cx.executor().advance_clock(Duration::from_millis(499));
    keys(cx, "escape");
    assert_eq!(text(&view, cx), "");
}

#[test]
fn leaving_the_page_remounts_the_composer() {
    // U07n: ChatSurface is `app/[workspaceId]/page.tsx`; another route
    // unmounts PromptInput (its cleanups flush the draft) and coming back
    // mounts a new one, which seeds the draft and refreshes its pickers
    // (:690, :713).
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    assert_eq!(gets(&fx, "/commands"), 1);
    typed(cx, "hello");
    // An Escape the old mount's clock keeps.
    keys(cx, "escape");
    typed(cx, " /co");
    assert_eq!(slash_hi(&view, cx), Some(0));
    keys(cx, "down down");
    assert_eq!(slash_hi(&view, cx), Some(2));
    view.update(cx, |v, cx| {
        v.show_toast("a notice", cx);
        v.open_lightbox("img-1", cx);
    });
    settle(cx);
    // Still debouncing: nothing saved yet.
    assert_eq!(fx.draft(S1), None);

    // Off the chat page.
    on_page(&view, cx, None, None);
    assert_eq!(
        fx.draft(S1),
        Some(json!({"text": "hello /co", "images": []})),
        "the unmount flushed the draft to its session"
    );
    assert_eq!(text(&view, cx), "");
    assert_eq!(editor_text(&view, cx), "");
    assert_eq!(slash_hi(&view, cx), None, "the picker closed");
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.toast(), None, "ChatSurface's toast went with the page");
        assert_eq!(v.lightbox(), None);
        assert_eq!(v.model().session_id(), None);
    });

    // Back: the seed brings the draft and its picker back, from its top.
    on_page(&view, cx, Some(W1), Some(S1));
    focus_box(&view, cx);
    assert_eq!(text(&view, cx), "hello /co");
    assert_eq!(editor_text(&view, cx), "hello /co");
    assert_eq!(slash_hi(&view, cx), Some(0), "a new picker");
    assert_eq!(gets(&fx, "/commands"), 2, "`useSdkCommands` loads again");
    // A new Escape clock: the picker takes the first Escape, the next
    // is the first the tracker sees, and it isn't a double.
    keys(cx, "escape");
    assert_eq!(slash_hi(&view, cx), None);
    keys(cx, "escape");
    assert_eq!(text(&view, cx), "hello /co");
    keys(cx, "escape");
    assert_eq!(text(&view, cx), "", "the next one pairs");
}

#[test]
fn the_new_box_has_no_undo_history() {
    // A new textarea: what the old one typed and deleted can't be undone
    // back into it.
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "abc");
    keys(cx, "backspace backspace backspace");
    assert_eq!(editor_text(&view, cx), "");
    on_page(&view, cx, None, None);
    on_page(&view, cx, Some(W1), Some(S1));
    focus_box(&view, cx);
    keys(cx, "cmd-z");
    assert_eq!(editor_text(&view, cx), "");
    assert_eq!(text(&view, cx), "");
}

#[test]
fn the_sudo_step_does_not_survive_a_remount() {
    // `sudoPrompt` and `bashRunning` are PromptInput state.
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "!sudo whoami");
    keys(cx, "enter");
    assert!(drawn(cx, "composer-sudo-modal"));
    let sudo = cx.update(|_, cx| view.read(cx).sudo_input().clone());
    cx.update(|window, cx| {
        let f = gpui::Focusable::focus_handle(sudo.read(cx), cx);
        window.focus(&f, cx);
    });
    typed(cx, "hunter2");
    on_page(&view, cx, None, None);
    on_page(&view, cx, Some(W1), Some(S1));
    assert!(!drawn(cx, "composer-sudo-modal"));
    assert_eq!(cx.update(|_, cx| sudo.read(cx).value().to_string()), "");
    assert!(
        fx.requests().iter().all(|(m, _, _)| m != "POST"),
        "nothing ran"
    );
}

#[test]
fn a_tab_switch_on_the_page_keeps_the_mount_and_another_workspace_remounts() {
    // PromptInput stays mounted across tab switches (the TS's own comment
    // at :352); another workspace's page is another mount (a new
    // document: the switcher sets `window.location.href`,
    // useWorkspaces.ts:166-179).
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    view.update(cx, |v, cx| v.show_toast("kept", cx));
    typed(cx, "one");
    keys(cx, "escape");
    // Same page, other tab and back: the Escape clock and the toast stay.
    on_page(&view, cx, Some(W1), Some(S2));
    on_page(&view, cx, Some(W1), Some(S1));
    focus_box(&view, cx);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).toast().map(str::to_owned))
            .as_deref(),
        Some("kept")
    );
    assert_eq!(text(&view, cx), "one");
    keys(cx, "escape");
    assert_eq!(text(&view, cx), "", "the Escape before the switch pairs");
    // Another workspace's chat page: a new mount.
    typed(cx, "two");
    keys(cx, "escape");
    on_page(&view, cx, Some(W2), Some(S1));
    focus_box(&view, cx);
    assert_eq!(
        cx.update(|_, cx| view.read(cx).toast().map(str::to_owned)),
        None
    );
    assert_eq!(text(&view, cx), "two", "the flushed draft seeded");
    keys(cx, "escape");
    assert_eq!(text(&view, cx), "two", "a new clock");
}
