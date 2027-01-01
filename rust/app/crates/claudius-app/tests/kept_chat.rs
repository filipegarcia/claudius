//! The shown chat is drawn from its last picture while only the page around
//! it changes (GP33): keys typed in the message box and its blinking caret
//! build none of the chat's rows, and what the page changes in the chat as
//! it draws shows in that draw. Nothing here forces a draw.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::fixture::{DEMO_START_MS, FixtureTranscripts, ids};
use claudius_chat::script::Script;
use claudius_chat::{TranscriptSource, TranscriptView};
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::{FixturePromptSource, PromptSource};
use gpui::{
    AppContext as _, Entity, Focusable as _, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

struct Page<'a> {
    shell: Entity<Shell>,
    chat: Entity<TranscriptView>,
    prompts: Arc<FixturePromptSource>,
    cx: &'a mut VisualTestContext,
}

/// The fixture shell over a chat of twenty rows, its message box focused.
fn open(app: &mut TestAppContext) -> Page<'_> {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let state = status.chat().clone();
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let mut s = Script::new(ids::DEMO, DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..20 {
        s.user(&format!("Prompt number {i}"));
    }
    src.insert(ids::DEMO, &s.lines());
    let fx = FixtureComposer::builtin(src.clone(), None);
    let prompts = FixturePromptSource::new();
    prompts.session(ids::DEMO);
    let source: Arc<dyn PromptSource> = prompts.clone();
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let look = Appearance::Fixed(ThemeName::Dark);
                    let mut shell = Shell::with_transcripts(data, transcripts, look, window, cx);
                    shell.set_status_target(status, cx);
                    shell.set_prompt_source(source, cx);
                    shell
                })
            })
        })
        .unwrap();
    let cx = Box::leak(Box::new(VisualTestContext::from_window(handle, app)));
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    cx.run_until_parked();
    state.update(|s| s.pending = false);
    cx.run_until_parked();
    let chat = shell.read_with(cx, |s, _| s.chat_view(ids::DEMO).expect("the chat"));
    let page = Page {
        shell,
        chat,
        prompts,
        cx,
    };
    let composer = page.shell.read_with(page.cx, |s, _| s.composer().unwrap());
    page.cx.update(|window, cx| {
        window.activate_window();
        let box_ = composer.read(cx).focus_handle(cx);
        window.focus(&box_, cx);
    });
    page.cx.run_until_parked();
    page.cx.simulate_mouse_move(
        gpui::point(px(2.), px(2.)),
        None,
        gpui::Modifiers::default(),
    );
    // The chat's scrollbar, shown as it opened at its end, goes after a while
    // without a scroll, by the real clock.
    for _ in 0..3 {
        std::thread::sleep(Duration::from_secs(1));
        page.cx.executor().advance_clock(Duration::from_secs(2));
        page.cx.run_until_parked();
    }
    // The first key after the mouse moved draws everything.
    page.cx.simulate_input("a");
    page.cx.run_until_parked();
    page
}

impl Page<'_> {
    /// The rows built and the draws made by `f`.
    fn cost(&mut self, f: impl FnOnce(&mut Self)) -> (usize, usize) {
        let count = |p: &mut Self| {
            let rows = p.chat.read_with(p.cx, |v, _| v.rows_built());
            (rows, p.cx.update(|window, _| window.frames_drawn()))
        };
        let before = count(self);
        f(self);
        let after = count(self);
        (after.0 - before.0, after.1 - before.1)
    }

    fn notify(&mut self) {
        self.shell.update(self.cx, |_, cx| cx.notify());
        self.cx.run_until_parked();
    }
}

#[test]
fn keys_and_blinks_build_no_rows_of_the_chat() {
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    let mut page = open(&mut app);
    let keys = page.cost(|p| {
        for letter in "bcdefghijk".chars() {
            p.cx.simulate_input(&letter.to_string());
            p.cx.run_until_parked();
        }
    });
    let blinks = page.cost(|p| {
        for _ in 0..10 {
            p.cx.executor().advance_clock(Duration::from_millis(500));
            p.cx.run_until_parked();
        }
    });
    eprintln!("ten keys: (rows, draws) {keys:?}; ten blinks: {blinks:?}");
    assert!(keys.1 >= 10 && blinks.1 >= 8, "they draw the window");
    assert_eq!((keys.0, blinks.0), (0, 0));
    let chat = page.cx.debug_bounds("transcript").expect("the chat");
    let list = page.cx.debug_bounds("chat-session").expect("its page");
    assert_eq!(chat.size.width, list.size.width);

    // A question arrives, which the page puts at the chat's end as it draws.
    let prompts = page.prompts.session(ids::DEMO);
    assert!(samples::seed(&prompts, "ask").is_empty());
    page.notify();
    page.notify();
    let costs: Vec<_> = (0..6).map(|_| page.cost(Page::notify)).collect();
    assert_eq!(costs[5].0, 0, "and then it is quiet again: {costs:?}");
    assert!(page.cx.debug_bounds("ask-question").is_some());
}
