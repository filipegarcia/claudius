//! The status line's page-side actions over the fixture shell (U09h,
//! U09d): the header's Compact sends what a typed `/compact` sends
//! (`startCompaction`'s `handleSend("/compact")`, ChatSurface.tsx:2150),
//! and Shift+Tab cycles the permission mode where ChatSurface's window
//! `keydown` handler would (:1199) and leaves it to the composer where
//! that handler steps aside (a box with text: PromptInput's list outdent,
//! or the browser's focus move). macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::SessionCall;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher,
    VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The fixture shell on its chat route, with the status line (its chat
/// idle: the fixture's shown session is running) and a composer.
fn open(app: &mut TestAppContext) -> (Entity<Shell>, Arc<FixtureComposer>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let chat = status.chat().clone();
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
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
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx.clone(), cx));
    settle(cx);
    chat.update(|s| s.pending = false);
    settle(cx);
    (shell, fx, cx)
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

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn focus_box(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
}

fn box_text(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        let c = shell.read(cx).composer().unwrap();
        c.read(cx).model().value().to_owned()
    })
}

fn mode(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        let v = shell.read(cx).status_view().expect("the status line");
        v.read(cx).props().expect("a chat").permission_mode.clone()
    })
}

fn sends(fx: &FixtureComposer) -> Vec<(String, SessionCall)> {
    fx.calls()
        .into_iter()
        .filter(|(_, c)| matches!(c, SessionCall::Send { .. }))
        .collect()
}

#[test]
fn compact_sends_what_a_typed_compact_sends() {
    let mut app = app();
    let (shell, fx, cx) = open(&mut app);
    assert!(cx.debug_bounds("status-line-compact").is_some());
    assert!(cx.debug_bounds("status-line-clear").is_some());
    click(cx, "status-line-compact");
    let from_button = sends(&fx);
    assert_eq!(from_button.len(), 1, "{from_button:?}");
    let SessionCall::Send { text, .. } = &from_button[0].1 else {
        unreachable!()
    };
    assert_eq!(text, "/compact");
    assert!(
        cx.read(|cx| shell.read(cx).status_view().unwrap().read(cx).compacting()),
        "the latch is on"
    );
    assert_eq!(box_text(&shell, cx), "", "the box is untouched");

    // The same `/compact` typed into the box.
    focus_box(&shell, cx);
    cx.simulate_input("/compact");
    settle(cx);
    let c = cx.read(|cx| shell.read(cx).composer().unwrap());
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
    let all = sends(&fx);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[1], all[0], "the same call to the same session");
}

#[test]
fn compact_keeps_a_draft_in_the_box() {
    let mut app = app();
    let (shell, fx, cx) = open(&mut app);
    focus_box(&shell, cx);
    cx.simulate_input("half a thought");
    settle(cx);
    click(cx, "status-line-compact");
    let s = sends(&fx);
    assert_eq!(s.len(), 1);
    assert!(matches!(&s[0].1, SessionCall::Send { text, .. } if text == "/compact"));
    assert_eq!(box_text(&shell, cx), "half a thought");
}

#[test]
fn advisor_without_a_session_card_opens_nothing() {
    // SessionCard listens for `OPEN_ADVISOR_PICKER_EVENT` only when it is
    // mounted with a picker (a live session): over the fixture the model
    // picker stays shut.
    let mut app = app();
    let (shell, fx, cx) = open(&mut app);
    focus_box(&shell, cx);
    cx.simulate_input("/advisor");
    settle(cx);
    let c = cx.read(|cx| shell.read(cx).composer().unwrap());
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
    assert_eq!(box_text(&shell, cx), "");
    assert!(sends(&fx).is_empty(), "nothing went to the session");
    let open = cx.read(|cx| shell.read(cx).status_view().unwrap().read(cx).open());
    assert_eq!(open, None);
}

#[test]
fn shift_tab_cycles_the_mode_from_an_empty_box_or_no_field() {
    // `e.key === "Tab" && e.shiftKey && !meta && !ctrl && !alt`; a
    // textarea / input target steps aside only with a value.
    let mut app = app();
    let (shell, _fx, cx) = open(&mut app);
    assert_eq!(mode(&shell, cx), "default");
    // The empty composer focused.
    focus_box(&shell, cx);
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(mode(&shell, cx), "acceptEdits");
    assert_eq!(box_text(&shell, cx), "");
    let still = cx.update(|window, cx| {
        let c = shell.read(cx).composer().unwrap();
        c.read(cx)
            .editor()
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    });
    assert!(still, "the focus didn't move back");
    // Nothing focused.
    cx.update(|window, cx| window.blur(cx));
    settle(cx);
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(mode(&shell, cx), "auto", "`PERMISSION_MODE_ORDER`");
    // With a modifier: not the binding.
    for chord in ["cmd-shift-tab", "ctrl-shift-tab", "alt-shift-tab", "tab"] {
        cx.simulate_keystrokes(chord);
        settle(cx);
        assert_eq!(mode(&shell, cx), "auto", "{chord}");
    }
}

/// GF630: under a dialog the chord goes back to its previous control.
#[test]
fn shift_tab_in_a_dialog_is_the_dialogs() {
    let mut app = app();
    let (shell, _fx, cx) = open(&mut app);
    click(cx, "tabs-close-all");
    let focused = |cx: &mut VisualTestContext| cx.update(|window, cx| window.focused(cx));
    let ok = focused(cx);
    cx.simulate_keystrokes("tab");
    settle(cx);
    assert_ne!(focused(cx), ok);
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(focused(cx), ok);
    assert_eq!(mode(&shell, cx), "default");
    // Nor with the focus lost from it.
    cx.update(|window, cx| window.blur(cx));
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(mode(&shell, cx), "default");
}

#[test]
fn shift_tab_in_a_box_with_text_is_the_composers() {
    let mut app = app();
    let (shell, _fx, cx) = open(&mut app);
    focus_box(&shell, cx);
    // A list line: PromptInput's Shift+Tab outdents it.
    cx.simulate_input("  - item");
    settle(cx);
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(box_text(&shell, cx), "- item");
    assert_eq!(mode(&shell, cx), "default", "the mode is left alone");
    // Any other text: still the box's (the browser moves focus).
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("hello");
    settle(cx);
    assert_eq!(box_text(&shell, cx), "hello");
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(mode(&shell, cx), "default");
    assert_eq!(box_text(&shell, cx), "hello");
}

#[test]
fn shift_tab_does_nothing_off_the_chat_page() {
    // ChatSurface's handler lives on the chat page only: a status line
    // whose chat outlives the page (a live chat kept mounted) doesn't
    // cycle from the Settings page.
    let mut app = app();
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let chat = claudius_status::FixtureStatus::new("s1");
    let target: Arc<dyn claudius_status::StatusTarget> = chat.clone();
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_status_target(target, cx);
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    settle(cx);
    let chat_route = cx.read(|cx| shell.read(cx).state().route().clone());
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    settle(cx);
    assert!(
        cx.read(|cx| shell.read(cx).status_view().is_some()),
        "the line (and its chat) outlive the page"
    );
    cx.update(|window, cx| window.blur(cx));
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert!(chat.posts().is_empty(), "{:?}", chat.posts());
    // Back on the chat page it cycles.
    shell.update(cx, |s, cx| s.navigate(chat_route, cx));
    settle(cx);
    cx.update(|window, cx| window.blur(cx));
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(
        chat.posts(),
        vec![(
            "POST /api/sessions/s1/mode".to_owned(),
            Some(r#"{"mode":"acceptEdits"}"#.to_owned())
        )]
    );
}

#[test]
fn the_shift_tab_rule() {
    use claudius_app::shortcuts::{ShiftTab, ShiftTabTarget, shift_tab};
    let t = |chord, on_chat, in_box, box_empty, in_field| {
        shift_tab(ShiftTabTarget {
            chord,
            on_chat,
            in_box,
            box_empty,
            in_field,
            on_control: false,
        })
    };
    // Not the chord, or off the chat page.
    assert_eq!(t(false, true, false, true, false), ShiftTab::Ignore);
    assert_eq!(t(true, false, false, true, false), ShiftTab::Ignore);
    // The composer: empty cycles, with text it's the box's.
    assert_eq!(t(true, true, true, true, true), ShiftTab::Cycle);
    assert_eq!(t(true, true, true, false, true), ShiftTab::Field);
    // Another text field (its value unread: counted as holding text).
    assert_eq!(t(true, true, false, true, true), ShiftTab::Field);
    // No field.
    assert_eq!(t(true, true, false, true, false), ShiftTab::Cycle);
    assert_eq!(t(true, true, false, false, false), ShiftTab::Cycle);
    // A button, a card, a dialog: back to the control before it.
    let on_control = ShiftTabTarget {
        chord: true,
        on_chat: true,
        box_empty: true,
        on_control: true,
        ..Default::default()
    };
    assert_eq!(shift_tab(on_control), ShiftTab::Field);
}

#[test]
fn shift_tab_on_a_button_goes_back_to_the_one_before() {
    let app = app();
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let chat = status.chat().clone();
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    // Under gpui-kit's `Root`, whose Tab it is, as the app's window.
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let look = Appearance::Fixed(ThemeName::Dark);
                    let mut shell = Shell::with_transcripts(data, src, look, window, cx);
                    shell.set_status_target(status, cx);
                    shell
                })
            })
        })
        .unwrap();
    let mut window = VisualTestContext::from_window(handle, &app);
    let cx = &mut window;
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    settle(cx);
    chat.update(|s| s.pending = false);
    settle(cx);

    focus_box(&shell, cx);
    let focused =
        |cx: &mut VisualTestContext| cx.update(|window, cx| window.focused(cx).expect("a focus"));
    cx.simulate_keystrokes("tab");
    settle(cx);
    let first = focused(cx);
    cx.simulate_keystrokes("tab");
    settle(cx);
    assert_ne!(focused(cx), first);
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(focused(cx), first);
    assert_eq!(mode(&shell, cx), "default");

    // With nothing focused, and in the empty box, it is the mode's.
    cx.update(|window, cx| window.blur(cx));
    settle(cx);
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(chat.posts().len(), 1, "{:?}", chat.posts());
    focus_box(&shell, cx);
    cx.simulate_keystrokes("shift-tab");
    settle(cx);
    assert_eq!(chat.posts().len(), 2, "{:?}", chat.posts());
}
