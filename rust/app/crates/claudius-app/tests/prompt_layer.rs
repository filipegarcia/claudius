//! U21c2q: the chat's modal prompts are the window's layer, not the chat
//! pane's. The TS's are `fixed inset-0` (Overlay.tsx:137,
//! PermissionPrompt.tsx:148, McpElicitationPrompt.tsx:104,
//! AskUserQuestionPrompt.tsx:332), the toast `fixed bottom-24 left-1/2`
//! (ChatSurface.tsx:3176) and the minimized plan's pill `fixed bottom-24
//! right-6` (PlanOverlay.tsx:44), and no ancestor of ChatSurface's makes a
//! containing block for `fixed`: they are placed on the viewport whatever
//! the title bar, the rails, the tab strip and the status line leave the
//! pane. The numbers are headless Chromium's, on a static page with the
//! chat route's ancestry class for class (the compiled globals.css, the
//! bundled Geist fonts; measured with and without the rails and bars, the
//! same each time).
//!
//! The shell draws the layer at its root, after its body and before its
//! other layers: a click over the rails or the tab strip lands on the
//! backdrop, the command palette (mounted after ChatSurface in the root
//! layout) still draws over the cards, and only the chat route shows
//! them. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::nav::FocusLevel;
use claudius_app::overlays::OverlayKind;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::{ChatPrompts, FixturePromptSource, FixturePrompts, PromptSource};
use gpui::{
    Bounds, Entity, Modifiers, Pixels, TestAppContext, TestDispatcher, VisualTestContext, point,
    px, size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";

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

/// The fixture shell on the demo chat, its prompts seeded with `kinds`
/// (`samples::seed`), in a `w x h` window.
fn open<'a>(
    app: &'a mut TestAppContext,
    kinds: &str,
    w: f32,
    h: f32,
) -> (
    Entity<Shell>,
    Arc<FixturePrompts>,
    &'a mut VisualTestContext,
) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let source = FixturePromptSource::new();
    let demo = source.session(ids::DEMO);
    assert!(samples::seed(&demo, kinds).is_empty());
    let prompts: Arc<dyn PromptSource> = source;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_prompt_source(prompts, cx);
        shell
    });
    cx.simulate_resize(size(px(w), px(h)));
    settle(cx);
    (shell, demo, cx)
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

/// The window's box.
fn window(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let size = cx.update(|window, _| window.viewport_size());
    Bounds::new(point(px(0.), px(0.)), size)
}

fn cards(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> ChatPrompts {
    cx.read(|cx| shell.read(cx).chat_prompts(ids::DEMO))
        .expect("the demo chat's cards")
}

fn route(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Route {
    cx.read(|cx| shell.read(cx).state().route().clone())
}

fn click(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
    cx.simulate_click(at, Modifiers::none());
    settle(cx);
}

/// Equal to the half pixel the 2x window snaps a centred box to.
#[track_caller]
fn near(a: Pixels, b: f32, what: &str) {
    let off = (f32::from(a) - b).abs();
    assert!(off <= 0.5, "{what}: {a:?}, wanted {b}");
}

/// The pane really is smaller than the window: the title bar, the tab
/// strip and the status line above it, the rails at its left (only the
/// nav rail below `lg`), so a layer drawn in it can't pass for the
/// window's.
#[track_caller]
fn pane_is_inside(cx: &mut VisualTestContext) {
    let pane = bounds(cx, "chat-session");
    let win = window(cx);
    assert!(pane.top() > px(60.), "{pane:?}");
    assert!(pane.left() > px(40.), "{pane:?}");
    assert!(pane.size.height < win.size.height - px(60.), "{pane:?}");
}

/// The permission and the elicitation cards' layer is the window (its
/// backdrop covers the title bar, the rails, the tab strip and the status
/// line), and their panels are `w-[min(620px,92vw)]` /
/// `w-[min(560px,92vw)]`, centred on the window (`flex items-center
/// justify-center`). Chromium, the same layers and panels: 620 wide at
/// x 330 in a 1280 x 800 window, 552 at x 24 in a 600 px one; 560 at x
/// 360, 552 at x 24; the top `(h - height) / 2` whatever the rails.
#[test]
fn the_cards_layer_is_the_window_and_centres_them_on_it() {
    for (kind, backdrop, modal, max, chromium) in [
        (
            "permission",
            "permission-backdrop",
            "permission-modal",
            620.,
            [(1280., 800., 330.), (1000., 700., 190.), (600., 700., 24.)],
        ),
        (
            "elicitation",
            "mcp-elicitation-backdrop",
            "mcp-elicitation-modal",
            560.,
            [(1280., 800., 360.), (1000., 700., 220.), (600., 700., 24.)],
        ),
    ] {
        for (w, h, left) in chromium {
            let mut app = app();
            let (_, _, cx) = open(&mut app, kind, w, h);
            let win = window(cx);
            assert_eq!(win.size, size(px(w), px(h)));
            pane_is_inside(cx);
            assert_eq!(bounds(cx, "prompt-overlays"), win, "{kind} {w}x{h}");
            assert_eq!(bounds(cx, backdrop), win, "{kind} {w}x{h}");
            let panel = bounds(cx, modal);
            let width = (0.92 * w).min(max);
            near(panel.size.width, width, "the panel's width");
            near(panel.left(), left, "the panel's left (Chromium's)");
            near(panel.left(), (w - width) / 2., "the panel's left");
            let top = (h - f32::from(panel.size.height)) / 2.;
            near(panel.top(), top, "the panel's top");
        }
    }
}

/// Chromium's long plan: nine paragraphs of the same sentence, far over
/// the preview's 70vh in every window tried.
fn long_plan() -> serde_json::Value {
    let para =
        "Move the settings reader into its own module and keep the old export for one release. "
            .repeat(30);
    serde_json::json!({
        "type": "plan_approval_request",
        "requestId": "req-plan-300",
        "toolUseId": "toolu_plan_300",
        "plan": ([para.trim_end(); 9].join("\n\n")),
    })
}

/// The plan overlay's panel hangs 8vh down from the window's top and is
/// at most 88vh of the window's height, `min(1024px, 92vw)` wide and
/// centred on it. The 70vh preview shares the body with the 89 px
/// feedback row (CC 2.1.341); header, note, footer and borders add
/// another 158 px. Both sides of the 88vh cap, in every focus mode.
/// Chromium (left, top, width, height; the body's scroll), the static card
/// of `rust/scripts/plan-editor-clip.test.mjs` (U43a): 128, 64, 1024,
/// 704, 103 at 1280 x 800; 40, 56, 920, 616, 121 at 1000 x 700; 208, 72,
/// 1024, 792, 85 at 1440 x 900; 208, 120, 1024, 1297, none at 1440 x 1500.
#[test]
fn the_plan_panel_is_8vh_down_and_88vh_of_the_window() {
    for (w, h, chromium, scrolls) in [
        (1280., 800., [128., 64., 1024., 704.], 103.),
        (1000., 700., [40., 56., 920., 616.], 121.),
        (1440., 900., [208., 72., 1024., 792.], 85.),
        (1440., 1500., [208., 120., 1024., 1297.], 0.),
    ] {
        let mut app = app();
        let (shell, demo, cx) = open(&mut app, "plan-mode", w, h);
        demo.event(long_plan());
        settle(cx);
        pane_is_inside(cx);
        let win = window(cx);
        assert_eq!(bounds(cx, "plan-overlay"), win, "{w}x{h}");
        let mut seen = None;
        for level in [FocusLevel::Off, FocusLevel::Focus, FocusLevel::Zen] {
            shell.update(cx, |s, cx| {
                s.update_state(cx, |st| {
                    st.set_focus(level);
                    Vec::new()
                })
            });
            settle(cx);
            let panel = bounds(cx, "plan-overlay-panel");
            let [left, top, width, height] = chromium;
            near(panel.left(), left, "the panel's left");
            near(panel.top(), top, "the panel's top");
            near(panel.size.width, width, "the panel's width");
            near(panel.size.height, height, "the panel's height");
            assert_eq!(panel.top(), px(0.08 * h), "8vh of the window");
            assert!(panel.size.height <= px(0.88 * h) + px(0.5), "{panel:?}");
            let max = cx.read(|cx| {
                let p = shell.read(cx).chat_prompts(ids::DEMO).expect("the cards");
                let plan = p.overlays.read(cx).plan().cloned().expect("the plan");
                plan.read(cx).body_scroll().max_offset().y
            });
            near(
                bounds(cx, "plan-feedback-row").size.height,
                89.,
                "the feedback row (Chromium's)",
            );
            near(max, scrolls, "the body's scroll");
            // The same in every focus level.
            match seen {
                None => seen = Some(panel),
                Some(first) => assert_eq!(panel, first, "{level:?}"),
            }
        }
        // Zen hides the rails: the pane moved, the panel didn't.
        assert_eq!(bounds(cx, "chat-session").left(), px(0.));
    }
}

/// The resurrected ask's layer is the window too (`fixed inset-0 p-4`):
/// its card `max-w-4xl` and centred, 896 wide at x 192 in Chromium's 1280
/// px window, 568 at x 16 in its 600 px one. The toast is `bottom-24
/// left-1/2 -translate-x-1/2`: its bottom 96 px over the window's, its
/// centre the window's (Chromium: bottom 704 of 800). The minimized
/// plan's pill is `bottom-24 right-6`: its bottom-right corner 96 and
/// 24 px in from the window's (Chromium: right 1256, bottom 704).
#[test]
fn the_ask_the_toast_and_the_pill_sit_on_the_window() {
    let input = serde_json::json!({ "questions": samples::ask_two("old")["questions"].clone() });
    for (w, h, width, left) in [(1280., 800., 896., 192.), (600., 700., 568., 16.)] {
        let mut app = app();
        let (shell, _, cx) = open(&mut app, "", w, h);
        let p = cards(&shell, cx);
        let live = cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx));
        assert!(!live);
        settle(cx);
        let win = window(cx);
        assert_eq!(bounds(cx, "ask-backdrop"), win, "{w}x{h}");
        let card = bounds(cx, "ask-user-question");
        near(card.size.width, width, "the ask's width");
        near(card.left(), left, "the ask's left");
        near(
            card.top(),
            (h - f32::from(card.size.height)) / 2.,
            "the ask's top",
        );
    }

    let mut app = app();
    let (shell, _, cx) = open(&mut app, "plan-mode,plan", 1280., 800.);
    let p = cards(&shell, cx);
    cx.update(|_, cx| {
        p.overlays
            .update(cx, |o, cx| o.show_toast("Plan accepted".into(), cx))
    });
    settle(cx);
    let toast = bounds(cx, "chat-toast");
    near(toast.bottom(), 800. - 96., "the toast's bottom");
    near(toast.center().x, 640., "the toast's centre");

    let minimize = bounds(cx, "plan-overlay-minimize").center();
    click(cx, minimize);
    assert!(!drawn(cx, "plan-overlay-panel"));
    let pill = bounds(cx, "plan-overlay-restore");
    near(pill.right(), 1280. - 24., "the pill's right");
    near(pill.bottom(), 800. - 96., "the pill's bottom");
    // It restores from there.
    click(cx, pill.center());
    assert!(drawn(cx, "plan-overlay-panel"));
}

/// The backdrop covers the rails and the tab strip, so a click over them
/// is the backdrop's: over the resurrected ask's, it hides the ask
/// (AskUserQuestionPrompt.tsx:337-341: click outside minimizes); over the
/// permission card's, the Git tile and the new-tab button under it do
/// nothing, and the card stays.
#[test]
fn a_click_over_the_rails_and_tabs_lands_on_the_backdrop() {
    let mut app = app();
    let (shell, demo, cx) = open(&mut app, "permission", 1280., 800.);
    let git = bounds(cx, "nav-nav.git").center();
    let new_tab = bounds(cx, "tabs-new").center();
    let before = route(&shell, cx);
    click(cx, git);
    click(cx, new_tab);
    assert_eq!(route(&shell, cx), before);
    assert_eq!(
        cx.read(|cx| shell.read(cx).chat_tab()).as_deref(),
        Some(ids::DEMO)
    );
    assert!(drawn(cx, "permission-modal"));
    assert!(demo.posts().is_empty(), "{:?}", demo.posts());

    let mut app = self::app();
    let (shell, _, cx) = open(&mut app, "", 1280., 800.);
    let p = cards(&shell, cx);
    let input = serde_json::json!({ "questions": samples::ask_two("old")["questions"].clone() });
    cx.update(|_, cx| p.reopen_ask("toolu_old", &input, cx));
    settle(cx);
    assert!(drawn(cx, "ask-backdrop"));
    let git = bounds(cx, "nav-nav.git").center();
    let before = route(&shell, cx);
    click(cx, git);
    assert!(!drawn(cx, "ask-backdrop"), "the click hid the ask");
    assert_eq!(route(&shell, cx), before, "and reached nothing under it");
}

/// The command palette is mounted after ChatSurface (app/layout.tsx), both
/// `z-50`: it draws over the cards. A click on its backdrop closes it,
/// not the plan overlay's (whose backdrop click does nothing).
#[test]
fn the_command_palette_draws_over_the_cards() {
    let mut app = app();
    let (shell, _, cx) = open(&mut app, "plan-mode,plan", 1280., 800.);
    assert!(drawn(cx, "plan-overlay-panel"));
    cx.simulate_keystrokes("cmd-k");
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).overlay_kind()),
        Some(OverlayKind::Palette)
    );
    // The bottom-left corner: both backdrops, neither panel.
    click(cx, point(px(12.), px(788.)));
    assert_eq!(cx.read(|cx| shell.read(cx).overlay_kind()), None);
    assert!(drawn(cx, "plan-overlay-panel"));
}

/// Only the chat route shows the cards (ChatSurface mounts them), and only
/// its shown tab's: another page or tab draws no layer.
#[test]
fn only_the_chat_route_shows_the_layer() {
    let mut app = app();
    let (shell, _, cx) = open(&mut app, "permission", 1280., 800.);
    assert!(drawn(cx, "prompt-overlays"));
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(W1, WorkspacePage::Git), cx)
    });
    settle(cx);
    assert!(!drawn(cx, "prompt-overlays"));
    assert!(!drawn(cx, "permission-modal"));
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(W1, WorkspacePage::Chat { session: None }), cx)
    });
    settle(cx);
    assert!(drawn(cx, "permission-modal"));
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab(ids::HOOKS))
    });
    settle(cx);
    assert!(!drawn(cx, "permission-modal"));
}

/// Over a live chat the route draws the session's transcript, and so its
/// cards, only once the transcripts' source holds it (as the transcript
/// branch drew them in the pane): before, the chat's state card and no
/// layer; then both.
#[test]
fn a_live_chat_shows_the_layer_once_its_transcript_is_held() {
    use claudius_chat::fixture::DEMO_START_MS;
    use claudius_chat::script::Script;
    let mut app = app();
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let src = Arc::new(FixtureTranscripts::new());
    let transcripts: Arc<dyn TranscriptSource> = src.clone();
    let source = FixturePromptSource::new();
    assert!(samples::seed(&source.session(ids::DEMO), "permission").is_empty());
    let prompts: Arc<dyn PromptSource> = source;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_prompt_source(prompts, cx);
        shell
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| {
            st.set_live_chat(true);
            Vec::new()
        })
    });
    settle(cx);
    assert!(drawn(cx, "chat-session"));
    assert!(!drawn(cx, "transcript"));
    assert!(!drawn(cx, "prompt-overlays"));
    assert!(!drawn(cx, "permission-modal"));

    let mut s = Script::new(ids::DEMO, DEMO_START_MS);
    s.ready().replay_done();
    s.user("Plan the port.");
    src.insert(ids::DEMO, &s.lines());
    settle(cx);
    assert!(drawn(cx, "transcript"));
    assert_eq!(bounds(cx, "permission-backdrop"), window(cx));
}
