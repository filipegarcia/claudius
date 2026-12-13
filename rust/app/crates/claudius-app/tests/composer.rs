//! The chat route's composer (U07): under the transcript, bound to the
//! shown tab, through tab switches and off the chat route.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use gpui::{
    Entity, Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext, point, px,
    size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";

fn open(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    open_with(app, LocalStore::in_memory())
}

/// The shell over `store`, its `localStorage`.
fn open_with(
    app: &mut TestAppContext,
    store: LocalStore,
) -> (Entity<Shell>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    settle(cx);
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

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn bound(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let composer = shell.read(cx).composer()?;
        composer.read(cx).model().session_id().map(str::to_owned)
    })
}

#[test]
fn the_composer_sits_under_the_transcript_bound_to_the_tab() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    assert_eq!(bound(&shell, cx).as_deref(), Some(ids::DEMO));
    let transcript = cx.debug_bounds("transcript").expect("the transcript");
    let composer = cx.debug_bounds("composer").expect("the composer");
    assert!(composer.top() >= transcript.bottom());
    assert!(cx.debug_bounds("composer-frame").is_some());
}

#[test]
fn the_composer_follows_the_tabs_and_the_route() {
    let mut app = app();
    let (shell, cx) = open(&mut app);
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.new_tab()));
    settle(cx);
    let fresh = cx
        .read(|cx| shell.read(cx).chat_tab())
        .expect("the new tab");
    assert_ne!(fresh, ids::DEMO);
    assert_eq!(bound(&shell, cx), Some(fresh));
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(W1, WorkspacePage::Git), cx)
    });
    settle(cx);
    assert_eq!(bound(&shell, cx), None);
    assert!(cx.debug_bounds("composer").is_none());
}

/// U21c2l: the composer's resize handle keeps its pinned height in the
/// window's `localStorage` (`claudius.prompt.maxHeight`,
/// PromptInput.tsx:438-456, :880-889): the shell's store hands it to the
/// composer it makes, and takes the handle's writes.
#[test]
fn the_composer_s_pinned_height_is_kept_in_the_shell_s_store() {
    const KEY: &str = "claudius.prompt.maxHeight";
    assert_eq!(claudius_composer::resize::STORAGE_KEY, KEY);
    let dir = std::env::temp_dir().join(format!("claudius-u21c2l-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("local-storage.json");
    let pin = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        cx.read(|cx| {
            let composer = shell.read(cx).composer().expect("the composer");
            composer.read(cx).user_max_px()
        })
    };
    let stored = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        cx.read(|cx| shell.read(cx).store().get(KEY).map(str::to_owned))
    };
    let input = |cx: &mut VisualTestContext| {
        f32::from(
            cx.debug_bounds("composer-input")
                .expect("drawn")
                .size
                .height,
        )
    };
    {
        // Nothing stored: no pin, the one-row box.
        let mut app = app();
        let (shell, cx) = open_with(&mut app, LocalStore::open(&path));
        assert_eq!(pin(&shell, cx), None);
        assert_eq!(stored(&shell, cx), None);
        assert_eq!(input(cx), 24.);
        // A drag of the handle, 100 px up: pinned, and stored on release.
        let grip = cx
            .debug_bounds("composer-resize-handle")
            .expect("the handle")
            .center();
        let to = point(grip.x, grip.y - px(100.));
        cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::default());
        settle(cx);
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        settle(cx);
        assert_eq!(input(cx), 124.);
        assert_eq!(stored(&shell, cx), None, "stored on release");
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        settle(cx);
        assert_eq!(pin(&shell, cx), Some(124.));
        assert_eq!(stored(&shell, cx).as_deref(), Some("124"));
    }
    {
        // The next launch reads the file: the composer mounts pinned.
        let store = LocalStore::open(&path);
        assert_eq!(store.get(KEY), Some("124"));
        let mut app = app();
        let (shell, cx) = open_with(&mut app, store);
        assert_eq!(pin(&shell, cx), Some(124.));
        assert_eq!(input(cx), 124.);
        // An arrow key's step is stored too, and a reset removes the item.
        let composer = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
        composer.update_in(cx, |v, window, cx| v.nudge_max_height(true, window, cx));
        settle(cx);
        assert_eq!(stored(&shell, cx).as_deref(), Some("148"));
        assert_eq!(LocalStore::open(&path).get(KEY), Some("148"));
        composer.update_in(cx, |v, _, cx| v.reset_max_height(cx));
        settle(cx);
        assert_eq!(pin(&shell, cx), None);
        assert_eq!(stored(&shell, cx), None);
        assert_eq!(LocalStore::open(&path).get(KEY), None);
        assert_eq!(input(cx), 24.);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
