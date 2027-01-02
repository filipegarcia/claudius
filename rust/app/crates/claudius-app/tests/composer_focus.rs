//! The composer's focus (U07f) and its pickers' window keys (U07h) in the
//! fixture shell, with the page around them: the box takes focus on the
//! chat page but not under a permission card (the window's focus still
//! does: mirrored), not from a prompt card's field, not from under the
//! help overlay, and back when the last prompt card closes with the focus
//! nowhere (U22l3); off the chat page it neither takes focus nor keys; an
//! open picker takes Escape before the permission card's window listener
//! and Tab (Shift or not) before ChatSurface's Shift+Tab, wherever the
//! focus is; with no picker, or one with no rows, those keys go where they
//! did (U09d).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::model::Menu;
use claudius_gpui_theme::ThemeName;
use claudius_prompts::target::samples;
use claudius_prompts::{FixturePromptSource, FixturePrompts, PromptSource};
use claudius_workspaces_ui::fixture::FixtureWorkspacesData;
use gpui::{
    Entity, Focusable as _, KeyUpEvent, Keystroke, Modifiers, TestAppContext, TestDispatcher,
    VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

struct Page<'a> {
    shell: Entity<Shell>,
    prompts: Arc<FixturePrompts>,
    cx: &'a mut VisualTestContext,
}

/// The fixture shell on its chat route: the status line (its chat idle),
/// the composer, and the shown session's prompt cards (`kinds`, the
/// samples' names; "" for none).
fn open<'a>(app: &'a mut TestAppContext, kinds: &str) -> Page<'a> {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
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
    Page { shell, prompts, cx }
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

impl Page<'_> {
    fn box_focused(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx.update(|window, cx| {
            let c = shell.read(cx).composer().expect("the composer");
            c.read(cx)
                .editor()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        })
    }

    fn focus_box(&mut self) {
        let shell = self.shell.clone();
        self.cx.update(|window, cx| {
            let c = shell.read(cx).composer().expect("the composer");
            let f = c.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        });
        settle(self.cx);
    }

    fn reactivate(&mut self) {
        self.cx.deactivate_window();
        self.cx.update(|window, _| window.activate_window());
        settle(self.cx);
    }

    fn typed(&mut self, text: &str) {
        self.cx.simulate_input(text);
        settle(self.cx);
    }

    fn keys(&mut self, k: &str) {
        self.cx.simulate_keystrokes(k);
        settle(self.cx);
    }

    fn text(&mut self) -> String {
        self.cx.read(|cx| {
            let c = self.shell.read(cx).composer().unwrap();
            c.read(cx).model().value().to_owned()
        })
    }

    fn menu(&mut self) -> Option<Menu> {
        self.cx.read(|cx| {
            let c = self.shell.read(cx).composer().unwrap();
            c.read(cx).model().menu()
        })
    }

    fn mode(&mut self) -> String {
        self.cx.read(|cx| {
            let v = self.shell.read(cx).status_view().expect("the status line");
            v.read(cx).props().expect("a chat").permission_mode.clone()
        })
    }

    fn permission(&mut self) -> Option<Entity<claudius_prompts::view::PermissionView>> {
        self.cx.read(|cx| {
            let p = self.shell.read(cx).chat_prompts(ids::DEMO)?;
            p.overlays.read(cx).permission().cloned()
        })
    }

    fn focus_decline(&mut self) {
        let card = self.permission().expect("the card");
        self.cx.update(|window, cx| {
            let f = card.read(cx).decline_handle().clone();
            window.focus(&f, cx);
        });
        settle(self.cx);
    }

    fn posts(&self) -> Vec<(String, String)> {
        self.prompts.posts()
    }
}

#[test]
fn the_box_takes_focus_on_the_chat_page_but_not_under_a_permission_card() {
    // PromptInput.tsx:484 on mount (a bound, ready session); :504 the
    // card's check in the frame.
    let mut plain = app();
    let mut p = open(&mut plain, "");
    assert!(p.box_focused());
    let mut carded = app();
    let mut p = open(&mut carded, "permission");
    assert!(p.permission().is_some());
    assert!(!p.box_focused(), "the card stops it");
    // The window `focus` listener doesn't look at the card (mirrored).
    p.reactivate();
    assert!(p.box_focused());
}

#[test]
fn a_prompt_cards_field_keeps_the_focus() {
    // The deny feedback box is a TEXTAREA: `inOtherEditor()` (:536).
    let mut app = app();
    let mut p = open(&mut app, "permission");
    let card = p.permission().expect("the card");
    card.update_in(p.cx, |v, window, cx| v.toggle_deny(window, cx));
    settle(p.cx);
    let feedback =
        p.cx.read(|cx| card.read(cx).feedback_input())
            .expect("the box");
    let in_feedback = |p: &mut Page<'_>| {
        let feedback = feedback.clone();
        p.cx.update(|window, cx| feedback.read(cx).focus_handle(cx).is_focused(window))
    };
    assert!(in_feedback(&mut p));
    p.reactivate();
    assert!(in_feedback(&mut p));
    assert!(!p.box_focused());
}

impl Page<'_> {
    /// A mouse click on the card's `selector`.
    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(b.center(), gpui::Modifiers::none());
        settle(self.cx);
    }
}

/// U22l3: a card answered with the mouse leaves the focus nowhere (its
/// button goes with it), and the composer takes it, in both stacks
/// (PromptInput's `useRefocusAfterPromptCards`): the next prompt is typed
/// without a click in the box.
#[test]
fn the_box_takes_the_focus_when_the_last_card_closes() {
    let mut app = app();
    let mut p = open(&mut app, "permission");
    p.cx.executor().advance_clock(Duration::from_millis(500));
    settle(p.cx);
    assert!(!p.box_focused(), "the card stops the box's own focus");
    p.click("permission-allow-once");
    assert!(p.permission().is_none(), "answered");
    assert!(p.box_focused(), "the box has it back");
    p.typed("now run the tests");
    assert_eq!(p.text(), "now run the tests");
}

/// U22l3: while another card waits in the queue, the next one is in front
/// of the box and the box waits for the last.
#[test]
fn the_box_waits_for_the_last_queued_card() {
    let mut app = app();
    let mut p = open(&mut app, "permission-queue");
    for left in [2, 1] {
        p.cx.executor().advance_clock(Duration::from_millis(500));
        settle(p.cx);
        p.click("permission-allow-once");
        assert!(p.permission().is_some(), "{left} still to answer");
        assert!(!p.box_focused(), "{left} still to answer");
    }
    p.cx.executor().advance_clock(Duration::from_millis(500));
    settle(p.cx);
    p.click("permission-allow-once");
    assert!(p.permission().is_none());
    assert!(p.box_focused());
}

/// U22l3: never from another control. A card answered from the keyboard
/// (its window Escape) while the transcript has the focus leaves it there.
#[test]
fn a_closing_card_takes_no_focus_from_another_control() {
    let mut app = app();
    let mut p = open(&mut app, "permission");
    p.cx.executor().advance_clock(Duration::from_millis(500));
    settle(p.cx);
    let transcript = p.cx.read(|cx| {
        p.shell
            .read(cx)
            .chat_view(ids::DEMO)
            .expect("the transcript")
            .read(cx)
            .focus_handle()
    });
    p.cx.update(|window, cx| window.focus(&transcript, cx));
    settle(p.cx);
    p.keys("escape");
    assert!(p.permission().is_none(), "Escape denied it");
    assert!(!p.box_focused());
    assert!(p.cx.update(|window, _| transcript.is_focused(window)));
}

#[test]
fn an_open_picker_takes_escape_before_the_permission_card() {
    // SlashCommandPicker.tsx:213 `stopPropagation()` in the window's
    // capture phase: PermissionPrompt's window Escape (:113) never sees
    // it, with the box focused or not.
    let mut app = app();
    let mut p = open(&mut app, "permission");
    p.cx.executor().advance_clock(Duration::from_millis(500));
    p.focus_box();
    p.typed("/co");
    assert!(matches!(p.menu(), Some(Menu::Slash(_))));
    p.keys("escape");
    assert!(p.menu().is_none());
    assert!(p.posts().is_empty(), "{:?}", p.posts());
    assert!(p.permission().is_some());
    // The focus on the card's decline, a picker open again.
    p.focus_box();
    p.typed("m");
    assert!(matches!(p.menu(), Some(Menu::Slash(_))));
    p.focus_decline();
    p.keys("escape");
    assert!(p.menu().is_none());
    assert!(p.posts().is_empty(), "{:?}", p.posts());
    // No picker: the card's Escape denies, as before, once the key came up
    // (held, it is the picker's: GF347).
    p.cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("escape").unwrap(),
    });
    p.keys("escape");
    let posts = p.posts();
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert!(posts[0].0.ends_with("/permission"), "{posts:?}");
    assert!(posts[0].1.contains(r#""kind":"deny""#), "{posts:?}");
}

#[test]
fn an_open_picker_takes_shift_tab_before_the_mode_cycle() {
    // The picker's capture listener picks on `e.key === "Tab"` and stops
    // the key, so ChatSurface's bubble-phase Shift+Tab (:1199) never runs.
    let mut app = app();
    let mut p = open(&mut app, "");
    assert!(p.box_focused());
    p.typed("/comp");
    assert!(matches!(p.menu(), Some(Menu::Slash(_))));
    p.cx.update(|window, cx| window.blur(cx));
    settle(p.cx);
    p.keys("shift-tab");
    assert_eq!(p.text(), "/compact ");
    assert_eq!(p.mode(), "default", "the mode is left alone");
    assert!(p.box_focused(), "the pick's frame focuses the box");
    // With the box focused, the same.
    p.typed("/comp");
    p.keys("shift-tab");
    assert_eq!(p.text(), "/compact /compact ");
    assert_eq!(p.mode(), "default");
    // No picker, nothing focused: U09d's cycle, unchanged.
    p.cx.update(|window, cx| window.blur(cx));
    settle(p.cx);
    p.keys("shift-tab");
    assert_eq!(p.mode(), "acceptEdits");
    assert_eq!(p.text(), "/compact /compact ");
}

#[test]
fn shift_tab_picks_from_the_emoji_and_at_pickers_and_cycles_past_an_empty_one() {
    // Each picker takes `e.key === "Tab"` while it has rows
    // (EmojiShortcodePicker.tsx:47, AtMentionPicker.tsx:163) and returns
    // at once with none (:35, :151, SlashCommandPicker.tsx:161), so
    // ChatSurface's Shift+Tab (:1199) cycles the mode.
    let mut app = app();
    let mut p = open(&mut app, "");
    let blur = |p: &mut Page<'_>| {
        p.cx.update(|window, cx| window.blur(cx));
        settle(p.cx);
    };
    p.typed("hi :smil");
    assert!(matches!(p.menu(), Some(Menu::Emoji(_))));
    blur(&mut p);
    p.keys("shift-tab");
    assert!(p.menu().is_none());
    assert!(!p.text().contains(":smil"), "{}", p.text());
    assert_eq!(p.mode(), "default");
    p.typed(" @slash");
    assert!(matches!(p.menu(), Some(Menu::At(_))));
    blur(&mut p);
    p.keys("shift-tab");
    assert!(p.menu().is_none());
    assert!(!p.text().ends_with("@slash"), "{}", p.text());
    assert!(
        p.text().contains(" @") && p.text().ends_with(' '),
        "{}",
        p.text()
    );
    assert_eq!(p.mode(), "default");
    // A slash query nothing matches: the picker is open with no rows.
    p.typed("/zzzq");
    assert!(p.menu().is_none());
    blur(&mut p);
    p.keys("shift-tab");
    assert_eq!(p.mode(), "acceptEdits");
    assert!(p.text().ends_with("/zzzq"), "{}", p.text());
}

#[test]
fn the_help_overlay_keeps_the_focus_until_it_closes() {
    // Deliberate: the overlay holds the keys here (the TS's listens on the
    // window), so the send's refocus (:1160) and the window's don't land
    // under it; closing it gives the focus back to the box.
    let mut app = app();
    let mut p = open(&mut app, "");
    assert!(p.box_focused());
    p.typed("/help");
    let c = p.cx.read(|cx| p.shell.read(cx).composer().unwrap());
    c.update_in(p.cx, |v, window, cx| v.submit(window, cx));
    settle(p.cx);
    assert_eq!(
        p.cx.read(|cx| p.shell.read(cx).overlay_kind()),
        Some(OverlayKind::Help)
    );
    assert!(!p.box_focused());
    p.reactivate();
    assert!(!p.box_focused());
    p.keys("escape");
    assert_eq!(p.cx.read(|cx| p.shell.read(cx).overlay_kind()), None);
    assert!(p.box_focused(), "the focus it opened over");
}

/// GF636: "Close all tabs" and the workspace tile's Delete stand in for the
/// blocking `confirm()`: back from another app, the keys are still theirs.
#[test]
fn a_question_keeps_the_focus_when_the_window_comes_back() {
    let mut app = app();
    let mut p = open(&mut app, "");
    p.shell.update(p.cx, |s, cx| {
        s.set_workspaces_data(Arc::new(FixtureWorkspacesData::demo()), cx)
    });
    p.focus_box();
    p.typed("half a thought");
    let ws = p.cx.read(|cx| {
        let shell = p.shell.read(cx);
        shell.state().active_workspace().unwrap().id.clone()
    });
    for (card, no, open_it) in [
        ("confirm-card", "confirm-no", None),
        (
            "ws-menu-confirm",
            "ws-menu-confirm-cancel",
            Some("ws-menu-delete"),
        ),
    ] {
        match open_it {
            None => p
                .shell
                .update(p.cx, |s, cx| s.update_state(cx, |s| s.close_all_tabs())),
            Some(item) => {
                p.shell
                    .update(p.cx, |s, cx| s.open_workspace_menu(&ws, (28., 60.), cx));
                settle(p.cx);
                let at = p.cx.debug_bounds(item).expect("the menu item").center();
                p.cx.simulate_click(at, Modifiers::none());
            }
        }
        settle(p.cx);
        assert!(p.cx.debug_bounds(card).is_some(), "{card}");
        p.reactivate();
        assert!(!p.box_focused(), "{card}");
        let cancel = p.cx.debug_bounds(no).expect("Cancel").center();
        p.cx.simulate_click(cancel, Modifiers::none());
        settle(p.cx);
        assert!(p.cx.debug_bounds(card).is_none(), "{card} answered");
        assert_eq!(p.text(), "half a thought");
        p.reactivate();
        assert!(p.box_focused(), "after {card}");
    }
}

/// GF637: an open `/` menu takes no key of the question asked over it.
#[test]
fn a_question_over_an_open_menu_has_the_keys() {
    let mut app = app();
    let mut p = open(&mut app, "");
    p.focus_box();
    p.typed("/re");
    assert!(p.menu().is_some());
    let ask = |p: &mut Page| {
        p.shell
            .update(p.cx, |s, cx| s.update_state(cx, |s| s.close_all_tabs()));
        settle(p.cx);
        assert!(p.cx.debug_bounds("confirm-card").is_some());
        assert!(!p.box_focused());
    };
    ask(&mut p);
    p.keys("escape");
    assert!(p.cx.debug_bounds("confirm-card").is_none(), "cancelled");
    assert!(p.menu().is_some(), "the menu is still there");
    ask(&mut p);
    p.keys("enter");
    assert!(p.cx.debug_bounds("confirm-card").is_none(), "answered");
    assert_ne!(p.text(), "/review ", "nothing was picked");
}

#[test]
fn off_the_chat_page_the_composer_takes_neither_focus_nor_keys() {
    // PromptInput is the chat page's: its listeners go with it, and so do
    // its pickers (U07n: leaving the page unmounts it). Coming back mounts
    // it again: the seed brings the draft back, `refreshPickerState` its
    // picker (PromptInput.tsx:713), and its become-ready effect focuses the
    // box.
    let mut app = app();
    let mut p = open(&mut app, "");
    p.typed("/re");
    p.keys("down");
    let chat_route = p.cx.read(|cx| p.shell.read(cx).state().route().clone());
    p.shell
        .update(p.cx, |s, cx| s.navigate(Route::Settings, cx));
    settle(p.cx);
    p.cx.update(|window, cx| window.blur(cx));
    settle(p.cx);
    p.reactivate();
    assert!(!p.box_focused());
    assert!(p.menu().is_none(), "the picker went with the page");
    p.keys("down");
    assert!(p.menu().is_none(), "the keys open nothing");
    assert_eq!(p.text(), "");
    let back = chat_route.clone();
    p.shell.update(p.cx, |s, cx| s.navigate(back, cx));
    settle(p.cx);
    assert!(p.box_focused());
    assert_eq!(p.text(), "/re");
    match p.menu() {
        Some(Menu::Slash(m)) => assert_eq!(m.hi, 0, "a new picker, from its top"),
        other => panic!("{other:?}"),
    }
    // Another page of the same workspace isn't ChatSurface's either.
    let Route::Workspace { id, .. } = chat_route.clone() else {
        panic!("{chat_route:?}")
    };
    p.shell.update(p.cx, |s, cx| {
        s.navigate(
            Route::Workspace {
                id,
                page: WorkspacePage::Git,
            },
            cx,
        )
    });
    settle(p.cx);
    assert!(p.menu().is_none());
    p.shell.update(p.cx, |s, cx| s.navigate(chat_route, cx));
    settle(p.cx);
    assert_eq!(p.text(), "/re");
}
