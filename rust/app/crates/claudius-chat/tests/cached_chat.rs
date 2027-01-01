//! A chat drawn from its last picture (GP33): a host that draws itself
//! again builds none of its rows, and whatever the host changes in the chat
//! while it draws shows in that same draw. Nothing here forces a draw.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_chat::cards::FileLink;
use claudius_chat::find_highlight::FindHighlight;
use claudius_chat::fixture::{CARDS_ROOT, DEMO_START_MS, FixtureTranscripts, ids};
use claudius_chat::rate_limit::Levers;
use claudius_chat::script::Script;
use claudius_chat::tips::TipContext;
use claudius_chat::verbose::Verbose;
use claudius_chat::{ClockOptions, HourCycle, TranscriptSource, TranscriptView};
use claudius_gpui_theme::ThemeName;
use futures::channel::oneshot;
use gpui::{
    AppContext as _, Context, Entity, IntoElement, Modifiers, ParentElement as _, Render,
    Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

type Change = Box<dyn FnOnce(&mut TranscriptView, &mut Context<TranscriptView>)>;

/// The shell: hands the chat what changed as it draws.
struct Host {
    chat: Entity<TranscriptView>,
    change: Option<Change>,
    /// The live ask at the chat's end, and whether this draw changes it.
    ask: Entity<Ask>,
    change_ask: bool,
}

struct Ask {
    text: usize,
    drawn: usize,
}

impl Render for Ask {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.drawn = self.text;
        div().child(format!("ask {}", self.text))
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(change) = self.change.take() {
            self.chat.update(cx, |v, cx| change(v, cx));
        }
        if std::mem::take(&mut self.change_ask) {
            self.ask.update(cx, |a, cx| {
                a.text += 1;
                cx.notify();
            });
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(TranscriptView::kept(&self.chat, cx))
    }
}

struct Ui<'a> {
    host: Entity<Host>,
    chat: Entity<TranscriptView>,
    cx: &'a mut VisualTestContext,
}

impl Ui<'_> {
    /// The host draws, after `f`: how many rows that built, and how often
    /// the window was drawn.
    fn draw(&mut self, f: impl FnOnce(&mut Host)) -> (usize, usize) {
        let count = |ui: &mut Self| {
            let rows = ui.chat.read_with(ui.cx, |v, _| v.rows_built());
            (rows, ui.cx.update(|window, _| window.frames_drawn()))
        };
        let before = count(self);
        self.host.update(self.cx, |h, cx| {
            f(h);
            cx.notify();
        });
        // The first draw after the change, and no later one.
        self.cx.cx.executor().run_until_parked();
        let after = count(self);
        (after.0 - before.0, after.1 - before.1)
    }
}

fn open<'a>(
    app: &'a mut TestAppContext,
    source: Arc<dyn TranscriptSource>,
    session: &'static str,
) -> Ui<'a> {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_context_menu::init(cx);
    });
    let (host, cx) = app.add_window_view(|_, cx| Host {
        chat: cx.new(|cx| {
            let mut v = TranscriptView::new(source, session, ThemeName::Dark, cx);
            v.set_now(DEMO_START_MS + 3_600_000.0, cx);
            v
        }),
        change: None,
        ask: cx.new(|_| Ask { text: 0, drawn: 0 }),
        change_ask: false,
    });
    cx.simulate_resize(size(px(1000.), px(900.)));
    cx.run_until_parked();
    let chat = host.read_with(cx, |h, _| h.chat.clone());
    let mut ui = Ui { host, chat, cx };
    for _ in 0..4 {
        ui.draw(|_| {});
    }
    ui
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

#[test]
fn what_the_host_changes_as_it_draws_shows_in_that_draw() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureTranscripts::builtin(), ids::DEMO);
    for _ in 0..10 {
        assert_eq!(ui.draw(|_| {}), (0, 1), "nothing changed");
    }
    let clock = ClockOptions {
        hour_cycle: Some(HourCycle::H23),
        ..Default::default()
    };
    let tips = TipContext {
        open_tabs: 7,
        ..Default::default()
    };
    let link = FileLink {
        workspace_id: "w".into(),
        cwd: CARDS_ROOT.into(),
    };
    let find = FindHighlight {
        query: "the".into(),
        match_case: false,
        use_regex: false,
        current_uuid: None,
        current_occurrence: 0,
    };
    let levers = Levers {
        model: Some("opus".into()),
        ..Default::default()
    };
    let changes: Vec<(&str, Change)> = vec![
        ("theme", Box::new(|v, cx| v.set_theme(ThemeName::Light, cx))),
        (
            "file link",
            Box::new(|v, cx| v.set_file_link(Some(link), cx)),
        ),
        (
            "workflow size",
            Box::new(|v, cx| v.set_card_settings(true, "zed", "large", cx)),
        ),
        (
            "image loader",
            Box::new(|v, cx| v.set_image_loader(Some(Arc::new(|_| oneshot::channel().1)), cx)),
        ),
        (
            "preview server",
            Box::new(|v, cx| v.set_preview_server(Some(Arc::new(|_| oneshot::channel().1)), cx)),
        ),
        ("tips", Box::new(|v, cx| v.set_tip_context(tips, cx))),
        (
            "row actions",
            Box::new(|v, cx| v.set_row_actions_enabled(false, cx)),
        ),
        (
            "workspace",
            Box::new(|v, cx| v.set_workspace_id(Some("w".into()), cx)),
        ),
        (
            "level",
            Box::new(|v, cx| v.set_verbose(Verbose::UltraVerbose, cx)),
        ),
        ("clock", Box::new(|v, cx| v.set_clock_options(clock, cx))),
        (
            "auto-continue",
            Box::new(|v, cx| v.set_auto_continue(true, cx)),
        ),
        ("stamps", Box::new(|v, cx| v.set_show_timestamps(false, cx))),
        ("levers", Box::new(|v, cx| v.set_levers(levers, cx))),
        (
            "find",
            Box::new(|v, cx| v.set_find_highlight(Some(find), cx)),
        ),
        (
            "find closed",
            Box::new(|v, cx| v.set_find_highlight(None, cx)),
        ),
        (
            "search hit",
            Box::new(|v, cx| v.set_search_highlight(Some("u".into()), cx)),
        ),
    ];
    for (what, change) in changes {
        let (rows, draws) = ui.draw(|h| h.change = Some(change));
        assert!(rows > 0, "{what}: the old picture stayed");
        assert_eq!(draws, 1, "{what}");
        // (What the change marked for the next draw.)
        ui.draw(|_| {});
        assert_eq!(ui.draw(|_| {}), (0, 1), "after {what}");
    }

    // The live ask: put in, then changed while the host draws.
    let ask = ui.host.read_with(ui.cx, |h, _| h.ask.clone());
    let tail = ask.clone();
    let (rows, _) = ui.draw(|h| h.change = Some(Box::new(|v, cx| v.set_tail(Some(tail), cx))));
    assert!(rows > 0, "the ask");
    ui.chat.update(ui.cx, |v, cx| v.jump_to_latest(cx));
    ui.draw(|_| {});
    ui.draw(|_| {});
    ui.draw(|h| h.change_ask = true);
    let (text, drawn) = ask.read_with(ui.cx, |a, _| (a.text, a.drawn));
    assert_eq!((text, drawn), (1, 1), "the ask's change");
}

/// A web page in the chat checks at each draw whether something covers it.
#[test]
fn a_chat_with_a_web_page_is_drawn_each_time() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Write a page.");
    s.tool(
        "msg_1",
        "toolu_1",
        "Write",
        json!({"file_path": format!("{CARDS_ROOT}/site/page.html"), "content": "<p>page</p>"}),
    );
    s.tool_result("toolu_1", "File created successfully.", false);
    let src = FixtureTranscripts::new();
    src.insert("s", &s.lines());
    let mut ui = open(&mut app, Arc::new(src), "s");
    let link = FileLink {
        workspace_id: "w".into(),
        cwd: CARDS_ROOT.into(),
    };
    ui.draw(|h| h.change = Some(Box::new(|v, cx| v.set_file_link(Some(link), cx))));
    ui.draw(|_| {});
    assert_eq!(ui.draw(|_| {}).0, 0);
    let toggle = |ui: &mut Ui| {
        let at = ui.cx.debug_bounds("file-preview-toggle").expect("the card");
        ui.cx.simulate_click(at.center(), Modifiers::default());
        for _ in 0..3 {
            ui.draw(|_| {});
        }
    };
    toggle(&mut ui);
    assert!(ui.cx.debug_bounds("html-preview-frame").is_some());
    assert!(ui.draw(|_| {}).0 > 0, "its page is open");
    toggle(&mut ui);
    assert!(ui.cx.debug_bounds("html-preview-frame").is_none());
    assert_eq!(ui.draw(|_| {}).0, 0, "its page is closed");
}

/// A running card's timer draws the chat while the card is in view only.
#[test]
fn a_running_card_out_of_view_draws_nothing() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Build it.");
    s.tool("msg_1", "toolu_1", "Bash", json!({"command": "make"}));
    for i in 0..40 {
        s.user(&format!("Prompt number {i}, long enough to take a line."));
    }
    let src = FixtureTranscripts::new();
    src.insert("s", &s.lines());
    let mut ui = open(&mut app, Arc::new(src), "s");
    assert!(
        ui.chat.read_with(ui.cx, |v, _| v.ticking()),
        "its timer runs"
    );
    let ten_seconds = |ui: &mut Ui| {
        let drawn = |ui: &mut Ui| ui.cx.update(|window, _| window.frames_drawn());
        let before = drawn(ui);
        for _ in 0..10 {
            ui.cx.executor().advance_clock(Duration::from_secs(1));
            ui.cx.run_until_parked();
        }
        drawn(ui) - before
    };
    let away = ten_seconds(&mut ui);
    // (The scrollbar, shown as the chat opened, draws a few.)
    assert!(away < 10, "{away} draws in ten seconds");
    let list = ui.chat.read_with(ui.cx, |v, _| v.list_state().clone());
    list.scroll_to(gpui::ListOffset::default());
    ui.chat.update(ui.cx, |_, cx| cx.notify());
    ui.cx.run_until_parked();
    assert!(ten_seconds(&mut ui) >= 10, "in view it counts");
}

/// GF726: the seven themes color code alike, so a new theme draws the code
/// blocks with the colors they have and parses none again.
#[test]
fn a_new_theme_parses_no_code_again() {
    use gpui_kit::component::highlighter::code_block_testing::lines_parsed;
    let blocks: String = (0..12)
        .map(|b| format!("Block {b}:\n\n```rust\nlet a{b} = {b};\nlet b = 2;\n```\n\n"))
        .collect();
    let frames = claudius_chat::script::turn("code", DEMO_START_MS, "show me", &blocks);
    let source = FixtureTranscripts::new();
    source.insert("code", &frames);
    let mut app = app();
    let mut ui = open(&mut app, Arc::new(source), "code");
    let before = lines_parsed();
    assert!(before >= 24, "{before} lines: the blocks are colored");
    for theme in [ThemeName::Light, ThemeName::Midnight, ThemeName::Dark] {
        ui.cx.update(|_, cx| claudius_gpui_theme::apply(theme, cx));
        ui.draw(|h| h.change = Some(Box::new(move |v, cx| v.set_theme(theme, cx))));
        ui.draw(|_| {});
        assert_eq!(lines_parsed() - before, 0, "{theme:?}");
    }
}
