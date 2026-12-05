//! The whole-chat drop zone (U07c4, PromptInput's `wideDropTarget`,
//! PromptInput.tsx:1759 and :1956) in the fixture shell: a file drag over
//! the chat container shows "Drop files to attach" over it, leaving the
//! container (or the window) hides it; a drop anywhere on the chat
//! attaches the files as a drop on the composer does (images inline,
//! other files as `@path`), once; the prompt cards sit over it: the
//! resurrected ask takes its own drops, the permission card occludes it
//! (no overlay, the drop lands nowhere), the inline ask takes none (the
//! composer gets them). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::path::PathBuf;
use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_composer::ComposerView;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::{ChatPrompts, FixturePromptSource, PromptSource};
use gpui::{
    Bounds, Entity, ExternalPaths, FileDropEvent, Pixels, Point, TestAppContext, TestDispatcher,
    VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5, 0x1c, 0x0c,
    0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64, 0x60, 0x00, 0x00,
    0x00, 0x06, 0x00, 0x02, 0x30, 0x81, 0xd0, 0x2f, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];

const OVERLAY: &str = "prompt-wide-drop-overlay";

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

struct Page<'a> {
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
}

/// The fixture shell on its chat route with the composer and the shown
/// session's prompt cards (`kinds`: the samples' names, "" for none).
fn open<'a>(app: &'a mut TestAppContext, kinds: &str) -> Page<'a> {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.snapshot());
    let chat = status.chat().clone();
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let source = FixturePromptSource::new();
    let prompts = source.session(ids::DEMO);
    if !kinds.is_empty() {
        assert!(samples::seed(&prompts, kinds).is_empty());
    }
    let source: Arc<dyn PromptSource> = source;
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_status_target(status, cx);
        shell.set_prompt_source(source, cx);
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    settle(cx);
    chat.update(|s| s.pending = false);
    settle(cx);
    Page { shell, cx }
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

/// A scratch dir under the test's target dir (never a user's files),
/// removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("chat-drop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Page<'_> {
    fn composer(&mut self) -> Entity<ComposerView> {
        self.cx
            .read(|cx| self.shell.read(cx).composer())
            .expect("the composer")
    }

    fn cards(&mut self) -> ChatPrompts {
        self.cx
            .read(|cx| self.shell.read(cx).chat_prompts(ids::DEMO))
            .expect("the shown chat's cards")
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    }

    fn center(&mut self, selector: &'static str) -> Point<Pixels> {
        self.bounds(selector).center()
    }

    fn overlay(&mut self) -> bool {
        self.cx.debug_bounds(OVERLAY).is_some()
    }

    fn enter(&mut self, at: Point<Pixels>, paths: Vec<PathBuf>) {
        self.cx.simulate_event(FileDropEvent::Entered {
            position: at,
            paths: ExternalPaths(paths.into()),
        });
        settle(self.cx);
    }

    fn move_to(&mut self, at: Point<Pixels>) {
        self.cx
            .simulate_event(FileDropEvent::Pending { position: at });
        settle(self.cx);
    }

    fn release(&mut self, at: Point<Pixels>) {
        self.cx
            .simulate_event(FileDropEvent::Submit { position: at });
        settle(self.cx);
    }

    fn drop_at(&mut self, at: Point<Pixels>, paths: Vec<PathBuf>) {
        self.enter(at, paths);
        self.move_to(at);
        self.release(at);
    }

    fn box_text(&mut self) -> String {
        let c = self.composer();
        self.cx.read(|cx| c.read(cx).model().value().to_owned())
    }

    fn box_images(&mut self) -> usize {
        let c = self.composer();
        self.cx.read(|cx| c.read(cx).model().images().len())
    }
}

#[test]
fn the_shell_makes_the_chat_the_composers_drop_zone() {
    // ChatSurface passes `wideDropTarget` to the main composer (:2934).
    let mut a = app();
    let mut p = open(&mut a, "");
    let c = p.composer();
    assert!(p.cx.read(|cx| c.read(cx).wide_drop_target()));
    assert!(!p.overlay(), "no drag, no overlay");
}

#[test]
fn a_file_drag_over_the_chat_shows_the_overlay_and_leaving_hides_it() {
    // `onEnter` → `setDragOver(true)`; the overlay covers the chat
    // container (`absolute inset-0`), not the side nav or the tabs.
    let dir = Scratch::new("drag");
    let notes = dir.file("notes.md", b"x");
    let mut a = app();
    let mut p = open(&mut a, "");
    let chat = p.bounds("chat-session");
    let inside = chat.center();
    p.enter(inside, vec![notes]);
    assert!(p.overlay(), "the drag over the chat shows it");
    assert_eq!(p.bounds(OVERLAY), chat, "it covers the chat container");
    let label = p.bounds("prompt-wide-drop-label");
    assert!(chat.contains(&label.center()));
    // The frame: inset 16 px left and right, the full height (`m-4 h-full
    // w-full` in a centring flex box).
    let frame = p.bounds("prompt-wide-drop-frame");
    assert_eq!(frame.origin.x, chat.origin.x + px(16.));
    assert_eq!(frame.size.width, chat.size.width - px(32.));
    assert_eq!(frame.size.height, chat.size.height);
    // Moving within keeps it; over the composer too (the overlay takes no
    // pointer).
    let composer = p.center("composer-frame");
    p.move_to(composer);
    assert!(p.overlay());
    // Leaving the container (the side nav) hides it, coming back shows it.
    let nav = p.center("nav-rail");
    p.move_to(nav);
    assert!(!p.overlay(), "leaving the chat hides it");
    p.move_to(inside);
    assert!(p.overlay());
    // The drag leaving the window ends it.
    p.cx.simulate_event(FileDropEvent::Exited);
    settle(p.cx);
    assert!(!p.overlay(), "the drag left the window");
    let c = p.composer();
    assert!(!p.cx.read(|cx| c.read(cx).wide_drag_over()));
}

#[test]
fn a_drop_on_the_chat_attaches_the_files_as_the_composers_own_drop_does() {
    // `onDropEvt` → `ingestFiles(files)`: the image inline with its token,
    // the other file as an `@path` mention; the overlay goes.
    let dir = Scratch::new("drop");
    let shot = dir.file("shot.png", PNG);
    let notes = dir.file("notes.md", b"hello");
    let mut a = app();
    let mut p = open(&mut a, "");
    let at = p.center("chat-session");
    p.enter(at, vec![shot.clone(), notes.clone()]);
    assert!(p.overlay());
    p.move_to(at);
    p.release(at);
    assert!(!p.overlay(), "the drop hides it");
    assert_eq!(p.box_images(), 1);
    assert_eq!(
        p.box_text(),
        format!("[Image #1] @{} ", notes.display()),
        "the token at the caret, the mention appended"
    );
    // A drop on the composer itself attaches once (no double ingest: the
    // composer takes no drop of its own in this mode).
    let frame = p.center("composer-frame");
    p.drop_at(frame, vec![notes.clone()]);
    assert_eq!(
        p.box_text(),
        format!("[Image #1] @{} @{} ", notes.display(), notes.display())
    );
    assert_eq!(p.box_images(), 1);
    // The container took it, so the drag is over for the zone too.
    let c = p.composer();
    assert!(!p.cx.update(|_, cx| c.read(cx).wide_drag_over()));
}

#[test]
fn a_drop_on_the_resurrected_ask_goes_to_the_ask() {
    // AskUserQuestionPrompt.tsx:166: the modal's root takes the drop, and
    // its backdrop covers the chat, so no overlay shows over it.
    let dir = Scratch::new("modal");
    let notes = dir.file("notes.md", b"x");
    let mut a = app();
    let mut p = open(&mut a, "");
    let cards = p.cards();
    let input = json!({ "questions": samples::ask_two("old")["questions"].clone() });
    let live =
        p.cx.update(|_, cx| cards.reopen_ask("toolu_old", &input, cx));
    assert!(!live);
    settle(p.cx);
    let v =
        p.cx.read(|cx| cards.overlays.read(cx).resurrected().cloned())
            .expect("the modal");
    let at = p.center("ask-user-question");
    p.enter(at, vec![notes.clone()]);
    assert!(!p.overlay(), "the backdrop occludes the chat");
    p.move_to(at);
    p.release(at);
    let other =
        p.cx.read(|cx| v.read(cx).form().working().custom.to_owned());
    assert_eq!(other, format!("@{}", notes.display()));
    assert_eq!(p.box_text(), "", "nothing reached the composer");
}

#[test]
fn a_drop_over_the_permission_card_lands_nowhere() {
    // PermissionPrompt sits outside the chat area (the TS's window then
    // navigates to the file; here nothing happens): no overlay, no drop.
    let dir = Scratch::new("permission");
    let notes = dir.file("notes.md", b"x");
    let mut a = app();
    let mut p = open(&mut a, "permission");
    let at = p.center("permission-backdrop");
    p.enter(at, vec![notes.clone()]);
    assert!(!p.overlay(), "the card's backdrop occludes the chat");
    p.move_to(at);
    p.release(at);
    assert_eq!(p.box_text(), "");
    assert_eq!(p.box_images(), 0);
    let cards = p.cards();
    assert!(p.cx.read(|cx| cards.overlays.read(cx).permission().is_some()));
}

#[test]
fn files_dropped_on_the_inline_ask_reach_the_composer() {
    // The inline card takes no drop (AskUserQuestionPrompt.tsx:158–161:
    // "the chat area's drop target already puts files in the composer"),
    // and the overlay shows over it.
    let dir = Scratch::new("inline");
    let notes = dir.file("notes.md", b"x");
    let mut a = app();
    let mut p = open(&mut a, "ask");
    let at = p.center("ask-user-question-inline");
    p.enter(at, vec![notes.clone()]);
    assert!(p.overlay(), "the inline card is part of the chat");
    p.move_to(at);
    p.release(at);
    assert!(!p.overlay());
    assert_eq!(p.box_text(), format!("@{} ", notes.display()));
}
