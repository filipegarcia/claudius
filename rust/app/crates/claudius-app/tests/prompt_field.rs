//! The composer and the prompt cards (U08e) in the fixture shell: the
//! cards ask the page what the focused field holds (the host's field
//! probe): a card's own focus waits while the user is mid-draft
//! (typing-focus.ts, PermissionPrompt.tsx:138, AskUserQuestionPrompt.tsx:180),
//! the resurrected ask's keys stand back while a field has focus (:268); a
//! paste on the ask goes into "Other" (:132) and one in a field stays
//! there; files dropped on the resurrected ask go into "Other" as `@path`
//! (:166), and neither the inline ask nor the other cards take a drop (the
//! inline ask's reach the composer through the chat's drop zone, U07c4).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::path::PathBuf;
use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::overlays::OverlayKind;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_prompts::arm::UNREAD_FIELD;
use claudius_prompts::target::samples;
use claudius_prompts::view::AskView;
use claudius_prompts::{ChatPrompts, FixturePromptSource, FixturePrompts, PromptSource};
use claudius_workspaces_ui::fixture::FixtureWorkspacesData;
use gpui::{
    AppContext as _, ClipboardItem, Entity, ExternalPaths, FileDropEvent, Focusable as _, Image,
    ImageFormat, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels, Point, TestAppContext,
    TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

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

/// The fixture shell on its chat route with the composer and the shown
/// session's prompt cards (`kinds`, the samples' names; "" for none).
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
    // The app's own window root, which walks the focus on Tab.
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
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
                })
            })
        })
        .unwrap();
    let cx = Box::leak(Box::new(VisualTestContext::from_window(handle, app)));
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

/// A scratch dir under the test's target dir (never a user's files),
/// removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("prompt-field-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, b"x").unwrap();
        p
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Page<'_> {
    fn cards(&mut self) -> ChatPrompts {
        self.cx
            .read(|cx| self.shell.read(cx).chat_prompts(ids::DEMO))
            .expect("the shown chat's cards")
    }

    fn composer(&mut self) -> Entity<claudius_composer::ComposerView> {
        self.cx
            .read(|cx| self.shell.read(cx).composer())
            .expect("the composer")
    }

    fn box_focused(&mut self) -> bool {
        let c = self.composer();
        self.cx
            .update(|window, cx| c.read(cx).focus_handle(cx).is_focused(window))
    }

    fn focus_box(&mut self) {
        let c = self.composer();
        self.cx.update(|window, cx| {
            let f = c.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        });
        settle(self.cx);
    }

    fn blur(&mut self) {
        self.cx.update(|window, cx| window.blur(cx));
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

    /// A key down, a frame, then its release, as the platform sends them
    /// (`keys` sends no release, where GPUI clicks a focused control on
    /// Enter and Space).
    fn press(&mut self, k: &'static str) {
        let keystroke = Keystroke::parse(k).expect("a keystroke");
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        settle(self.cx);
        self.cx.simulate_event(KeyUpEvent { keystroke });
        settle(self.cx);
    }

    fn paste(&mut self, item: ClipboardItem) {
        self.cx.write_to_clipboard(item);
        self.keys("cmd-v");
    }

    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(b.center(), Modifiers::default());
        settle(self.cx);
    }

    fn drop_at(&mut self, at: Point<Pixels>, paths: Vec<PathBuf>) {
        self.cx.simulate_event(FileDropEvent::Entered {
            position: at,
            paths: ExternalPaths(paths.into()),
        });
        self.cx
            .simulate_event(FileDropEvent::Pending { position: at });
        self.cx
            .simulate_event(FileDropEvent::Submit { position: at });
        settle(self.cx);
    }

    fn center(&mut self, selector: &'static str) -> Point<Pixels> {
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
            .center()
    }

    fn box_text(&mut self) -> String {
        let c = self.composer();
        self.cx.read(|cx| c.read(cx).model().value().to_owned())
    }

    fn box_images(&mut self) -> usize {
        let c = self.composer();
        self.cx.read(|cx| c.read(cx).model().images().len())
    }

    /// What the cards see the focused field hold (their own fields, then
    /// the shell's probe).
    fn field_text(&mut self) -> Option<String> {
        let overlays = self.cards().overlays;
        self.cx
            .update(|window, cx| overlays.read(cx).focused_field(window, cx))
    }

    /// Reopens a past ask: the resurrected modal.
    fn reopen(&mut self) -> Entity<AskView> {
        let cards = self.cards();
        let input = json!({ "questions": samples::ask_two("old")["questions"].clone() });
        let live = self
            .cx
            .update(|_, cx| cards.reopen_ask("toolu_old", &input, cx));
        assert!(!live);
        settle(self.cx);
        self.resurrected().expect("the modal")
    }

    fn resurrected(&mut self) -> Option<Entity<AskView>> {
        let cards = self.cards();
        self.cx
            .read(|cx| cards.overlays.read(cx).resurrected().cloned())
    }

    fn inline(&mut self) -> Entity<AskView> {
        let cards = self.cards();
        self.cx
            .read(|cx| cards.inline.read(cx).view().cloned())
            .expect("the live ask")
    }

    /// The focus is in the card: its own, or a control's in it (a pressed
    /// option holds it, as the TS's option `<button>` does,
    /// AskUserQuestionPrompt.tsx:126-127, 489).
    fn within(&mut self, v: &Entity<AskView>) -> bool {
        let v = v.clone();
        self.cx
            .update(|window, cx| v.read(cx).focus_handle(cx).contains_focused(window, cx))
    }

    /// The active question and its highlighted option.
    fn at(&mut self, v: &Entity<AskView>) -> (usize, usize) {
        let v = v.clone();
        self.cx.read(|cx| {
            let f = v.read(cx).form();
            (f.active, f.focused_option)
        })
    }

    fn other(&mut self, v: &Entity<AskView>) -> (bool, String) {
        let v = v.clone();
        self.cx.read(|cx| {
            let w = v.read(cx).form().working();
            (w.show_other, w.custom.to_owned())
        })
    }

    fn picked(&mut self, v: &Entity<AskView>) -> Vec<String> {
        let v = v.clone();
        self.cx
            .read(|cx| v.read(cx).form().working().selected_labels.clone())
    }

    fn decline_focused(&mut self) -> Option<bool> {
        let cards = self.cards();
        self.cx.update(|window, cx| {
            let v = cards.overlays.read(cx).permission().cloned()?;
            Some(v.read(cx).decline_handle().is_focused(window))
        })
    }

    fn default_to_no(&mut self, id: &str) {
        let mut req = samples::permission_bash(id);
        req["defaultToNo"] = json!(true);
        self.prompts.event(req);
        settle(self.cx);
    }
}

#[test]
fn the_mid_draft_guard_holds_the_decline_while_the_box_has_a_draft() {
    // PermissionPrompt.tsx:138–144: a `defaultToNo` card focuses its
    // decline, unless `isTypingInField(document.activeElement)` (CC
    // 2.1.299): an Enter meant to send the draft would deny it unseen.
    let mut a = app();
    let mut p = open(&mut a, "");
    p.focus_box();
    p.typed("half a thought");
    p.default_to_no("p1");
    assert_eq!(p.decline_focused(), Some(false));
    assert!(p.box_focused(), "the draft keeps the focus");

    // An empty box isn't mid-draft (typing-focus.ts:27), nor a blank one
    // (`trim()`, :43): the decline takes the focus.
    for draft in ["", " \n "] {
        let mut a = app();
        let mut p = open(&mut a, "");
        p.focus_box();
        if !draft.is_empty() {
            p.typed(draft);
        }
        p.default_to_no("p1");
        assert_eq!(p.decline_focused(), Some(true), "{draft:?}");
        assert!(!p.box_focused());
    }
}

#[test]
fn the_resurrected_ask_takes_the_focus_unless_the_box_has_a_draft() {
    // AskUserQuestionPrompt.tsx:180–186: the modal's first option takes
    // focus once per request, unless the user is typing in a field.
    let mut a = app();
    let mut p = open(&mut a, "");
    p.focus_box();
    let v = p.reopen();
    assert_eq!(p.at(&v), (0, 0));
    let first =
        p.cx.read(|cx| v.read(cx).option_handle(0).cloned())
            .unwrap();
    assert!(
        p.cx.update(|window, _| first.is_focused(window)),
        "its first option has the focus"
    );
    assert!(!p.box_focused());

    let mut a = app();
    let mut p = open(&mut a, "");
    p.focus_box();
    p.typed("x");
    let v = p.reopen();
    assert!(!p.within(&v));
    assert!(p.box_focused());
}

impl Page<'_> {
    /// Tab until the control named `name` has the focus.
    fn tab_to(&mut self, name: &str) {
        let mut seen = Vec::new();
        for _ in 0..60 {
            self.press("tab");
            let tree = self
                .cx
                .update(|window, _| claudius_a11y::Tree::of(window))
                .expect("a tree");
            let node = tree.node(tree.focus());
            let now = node.and_then(|n| n.label()).unwrap_or_default().to_owned();
            if now == name {
                return;
            }
            seen.push(now);
        }
        panic!("Tab never reached {name}: {seen:?}");
    }
}

/// The shell's keys reach the cards as the cards' own tests send them
/// (GF626, GF83, GF620).
#[test]
fn the_cards_keys_work_in_the_shell() {
    let mut a = app();
    let mut p = open(&mut a, "");
    assert!(p.cx.simulate_a11y_activation());
    let v = p.reopen();
    // An option is named with its description, as the TS button is.
    p.tab_to("In memory Fast, gone on restart 2");
    assert_eq!(p.at(&v), (0, 1));
    assert!(p.picked(&v).is_empty());
    p.press("enter");
    assert_eq!(p.at(&v), (1, 0), "picked, and on to the next question");
    // From the shown question's chip (Shift+Tab is the permission mode's).
    p.click("ask-tab-1");
    p.tab_to("Minimize");
    p.press("enter");
    assert!(p.cx.debug_bounds("ask-backdrop").is_none());
    assert!(p.prompts.posts().is_empty(), "Minimize sends nothing");
    let picked =
        p.cx.read(|cx| v.read(cx).form().working[0].selected_labels.clone());
    assert_eq!(picked, ["In memory"]);

    let mut a = app();
    let mut p = open(&mut a, "");
    assert!(p.cx.simulate_a11y_activation());
    p.cx.simulate_resize(size(px(800.), px(600.)));
    let mut ask = samples::permission_bash("p1");
    ask["description"] = json!("About the command. ".repeat(80));
    ask["input"] = json!({ "command": "echo one\n".repeat(80) });
    p.prompts.event(ask);
    settle(p.cx);
    p.click("permission-input-toggle");
    p.tab_to("Allow once");
    let card = p.cards();
    let scroll = p.cx.read(|cx| {
        let v = card.overlays.read(cx).permission().cloned().unwrap();
        v.read(cx).scroll().clone()
    });
    p.press("home");
    assert_eq!(scroll.offset().y, px(0.));
    p.press("end");
    assert_eq!(scroll.offset().y, -scroll.max_offset().y);
    assert!(scroll.max_offset().y > px(0.));
    assert!(p.prompts.posts().is_empty());
}

#[test]
fn the_probe_reads_the_box_the_cards_and_counts_another_field_as_typed() {
    let mut a = app();
    let mut p = open(&mut a, "ask");
    // The box: its text, blank or not.
    p.focus_box();
    assert_eq!(p.field_text().as_deref(), Some(""));
    p.typed("abc");
    assert_eq!(p.field_text().as_deref(), Some("abc"));
    // Nothing focused, or the card: not a field.
    p.blur();
    assert_eq!(p.field_text(), None);
    let v = p.inline();
    p.click("ask-option-other");
    let other =
        p.cx.read(|cx| v.read(cx).other_input())
            .expect("the Other box");
    assert!(
        p.cx.update(|window, cx| other.read(cx).focus_handle(cx).is_focused(window)),
        "picking Other focuses its box"
    );
    p.typed("my answer");
    // A card's field: its text.
    assert_eq!(p.field_text().as_deref(), Some("my answer"));
    // A field the page can't read (the palette's): counted as typed in.
    p.focus_box();
    p.keys("cmd-k");
    assert_eq!(
        p.cx.read(|cx| p.shell.read(cx).overlay_kind()),
        Some(OverlayKind::Palette)
    );
    assert_eq!(p.field_text().as_deref(), Some(UNREAD_FIELD));
}

#[test]
fn the_cards_read_their_own_fields() {
    // `document.activeElement.value` (typing-focus.ts:30) for each card's
    // field, read by the cards themselves (a blank one doesn't count as
    // typed in, which the page's unread answer would).
    // The deny feedback (`autoFocus`).
    let mut a = app();
    let mut p = open(&mut a, "permission");
    p.click("permission-deny-toggle");
    assert_eq!(p.field_text().as_deref(), Some(""));
    p.typed("use a PR");
    assert_eq!(p.field_text().as_deref(), Some("use a PR"));
    drop(p);
    // An elicitation field.
    let mut a = app();
    let mut p = open(&mut a, "elicitation");
    p.click("mcp-elicitation-field-title");
    assert_eq!(p.field_text().as_deref(), Some(""));
    p.typed("Port");
    assert_eq!(p.field_text().as_deref(), Some("Port"));
    drop(p);
    // The plan's editor, over the plan.
    let mut a = app();
    let mut p = open(&mut a, "plan");
    p.click("plan-overlay-edit");
    let editor = p.cards().overlays;
    let draft = p.cx.read(|cx| {
        let plan = editor.read(cx).plan().expect("the plan").clone();
        let e = plan.read(cx).editor().expect("the editor");
        e.read(cx).value().to_string()
    });
    assert!(!draft.is_empty());
    assert_eq!(p.field_text(), Some(draft));
    drop(p);
    // The resurrected ask's "Other".
    let mut a = app();
    let mut p = open(&mut a, "");
    let v = p.reopen();
    p.click("ask-option-other");
    assert!(p.cx.read(|cx| v.read(cx).other_input()).is_some());
    assert_eq!(p.field_text().as_deref(), Some(""));
    p.typed("mine");
    assert_eq!(p.field_text().as_deref(), Some("mine"));
}

#[test]
fn the_sudo_field_answers_masked_and_counts_as_a_field() {
    let mut a = app();
    let mut p = open(&mut a, "");
    p.focus_box();
    p.typed("!sudo whoami");
    p.keys("enter");
    assert!(p.cx.debug_bounds("composer-sudo-modal").is_some());
    let c = p.composer();
    let sudo = p.cx.read(|cx| c.read(cx).sudo_input().clone());
    p.cx.update(|window, cx| {
        let f = sudo.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(p.cx);
    assert_eq!(p.field_text().as_deref(), Some(""));
    p.typed("pw d");
    assert_eq!(
        p.field_text().as_deref(),
        Some("\u{2022}\u{2022} \u{2022}"),
        "the password never leaves the field"
    );
    // The resurrected ask doesn't take the focus from it, and its keys
    // stand back while it has the focus (`inField`, :268).
    let v = p.reopen();
    assert!(!p.within(&v));
    p.keys("1");
    assert!(p.picked(&v).is_empty());
    assert_eq!(p.cx.read(|cx| sudo.read(cx).value().to_string()), "pw d1");
}

#[test]
fn the_asks_keys_stand_back_while_the_box_has_the_focus() {
    // AskUserQuestionPrompt.tsx:265–275: `inField` (an INPUT / TEXTAREA
    // target) lets digits, arrows and Enter through; Escape still
    // dismisses.
    let mut a = app();
    let mut p = open(&mut a, "");
    let v = p.reopen();
    p.focus_box();
    p.keys("1");
    assert!(p.picked(&v).is_empty(), "the digit went to the box");
    assert_eq!(p.box_text(), "1");
    // Focus elsewhere (nothing): the modal's keys again.
    p.blur();
    p.keys("2");
    assert_eq!(p.picked(&v), ["In memory"]);
    assert_eq!(p.box_text(), "1");
    // A pressed option isn't a field.
    p.click("ask-option-0");
    assert!(p.within(&v));
    p.keys("2");
    assert_eq!(p.picked(&v), ["In memory"]);
    p.keys("escape");
    assert!(p.resurrected().is_none());
}

#[test]
fn a_paste_on_the_ask_goes_into_other_and_one_in_a_field_stays_there() {
    // AskUserQuestionPrompt.tsx:132–142 (CC 2.1.314): with the focus on an
    // option (a press on the card), a paste opens Other and appends the
    // cleaned text; a TEXTAREA / INPUT target keeps its own paste.
    let mut a = app();
    let mut p = open(&mut a, "ask");
    let v = p.inline();
    p.focus_box();
    p.click("ask-option-0");
    assert!(p.within(&v), "a press on the card takes the focus");
    assert_eq!(p.picked(&v), ["SQLite"]);
    p.paste(ClipboardItem::new_string("one\r\ntwo\u{200B}".into()));
    assert_eq!(p.other(&v), (true, "one\ntwo".into()));
    assert!(p.picked(&v).is_empty(), "single-select drops the pick");
    assert_eq!(p.box_text(), "", "not the box's");
    // Other took the focus (the paste's nonce, :151): a paste there is the
    // field's own, at its caret, without appendToOther's space.
    let other =
        p.cx.read(|cx| v.read(cx).other_input())
            .expect("the Other box");
    assert!(p.cx.update(|window, cx| other.read(cx).focus_handle(cx).is_focused(window)));
    p.paste(ClipboardItem::new_string("three".into()));
    assert_eq!(p.other(&v), (true, "one\ntwothree".into()));
    // The box's paste is the box's.
    p.focus_box();
    p.paste(ClipboardItem::new_string("four".into()));
    assert_eq!(p.box_text(), "four");
    assert_eq!(p.other(&v).1, "one\ntwothree");
    // An image has no text: the card takes nothing, and it isn't the
    // composer's either.
    p.click("ask-option-1");
    assert!(p.within(&v));
    let png = Image::from_bytes(ImageFormat::Png, vec![0x89, b'P', b'N', b'G']);
    p.paste(ClipboardItem::new_image(&png));
    assert_eq!(p.other(&v).1, "one\ntwothree");
    assert_eq!(p.box_images(), 0);
    // Only the paste chord pastes: not a bare V, not another Cmd chord.
    p.cx.write_to_clipboard(ClipboardItem::new_string("six".into()));
    p.keys("v");
    p.keys("cmd-c");
    p.keys("cmd-shift-v");
    assert!(p.within(&v));
    assert_eq!(p.other(&v).1, "one\ntwothree");
    // With the focus outside the card, a paste isn't the card's: `onPaste`
    // is on the card, not the window.
    p.blur();
    p.paste(ClipboardItem::new_string("five".into()));
    assert_eq!(p.other(&v).1, "one\ntwothree");
    assert_eq!(p.box_text(), "four");
}

#[test]
fn enter_on_a_pressed_option_moves_on_without_pressing_it() {
    // AskUserQuestionPrompt.tsx:276-303, from a pressed option (it holds
    // the focus, :489): a digit picks, the arrows move the highlight only,
    // and Enter moves on or submits. Enter is `preventDefault`ed (:296),
    // which cancels the focused button's own activation: it picks nothing.
    // GPUI clicks a focused control on Enter's release, which the
    // overlays swallow once the modal took the Enter (U22l1). Space is
    // the button's own click (:261).
    let mut a = app();
    let mut p = open(&mut a, "");
    let v = p.reopen();
    p.click("ask-option-0");
    assert!(p.within(&v));
    assert_eq!(p.picked(&v), ["SQLite"]);
    p.press("2");
    assert_eq!(p.picked(&v), ["In memory"]);
    assert_eq!(p.at(&v), (0, 1));
    p.press("up");
    assert_eq!(p.at(&v), (0, 0));
    p.press("down");
    assert_eq!(p.at(&v), (0, 1));
    assert_eq!(p.picked(&v), ["In memory"]);
    p.press("enter");
    assert_eq!(p.at(&v), (1, 0), "Enter moved on");
    assert!(p.picked(&v).is_empty(), "and pressed nothing there");
    // The last question isn't ready: Enter does nothing.
    p.press("enter");
    assert!(p.picked(&v).is_empty());
    assert!(p.resurrected().is_some());
    // Space clicks the pressed option (multi-select: a toggle).
    p.click("ask-option-1");
    assert_eq!(p.picked(&v), ["Git"]);
    p.press("space");
    assert!(p.picked(&v).is_empty());
    p.press("space");
    assert_eq!(p.picked(&v), ["Git"]);
    // Ready: Enter submits the picks as they are.
    p.press("enter");
    assert!(p.resurrected().is_none());
    let posts = p.prompts.posts();
    assert_eq!(posts.len(), 1, "{posts:?}");
    assert!(posts[0].1.contains("In memory") && posts[0].1.contains("Git"));
    assert!(!posts[0].1.contains("Chat"), "{}", posts[0].1);
}

#[test]
fn the_resurrected_ask_takes_a_paste_once_it_opens() {
    // Its first option's focus is the paste's anchor (:176).
    let mut a = app();
    let mut p = open(&mut a, "");
    p.blur();
    let v = p.reopen();
    assert!(p.within(&v));
    p.paste(ClipboardItem::new_string("from the clipboard".into()));
    assert_eq!(p.other(&v), (true, "from the clipboard".into()));
}

#[test]
fn files_dropped_on_the_resurrected_ask_go_into_other_as_mentions() {
    // AskUserQuestionPrompt.tsx:163–174: the modal only; images skipped;
    // `@` + the OS path, space-joined; anywhere on the modal's root, the
    // dimmed area too.
    let dir = Scratch::new("modal");
    let notes = dir.file("notes.md");
    let shot = dir.file("shot.png");
    let spaced = dir.file("a b.txt");
    let mut a = app();
    let mut p = open(&mut a, "");
    let v = p.reopen();
    let card = p.center("ask-user-question");
    p.drop_at(card, vec![notes.clone(), shot.clone(), spaced.clone()]);
    let want = format!("@{} @{}", notes.display(), spaced.display());
    assert_eq!(p.other(&v), (true, want.clone()));
    // Only images: nothing.
    p.drop_at(card, vec![shot.clone()]);
    assert_eq!(p.other(&v).1, want);
    // The dimmed area is the modal's root too (below the 32 px title bar,
    // which is over it: `z-index: 100`, U21c2w).
    let b = p.cx.debug_bounds("ask-backdrop").expect("the backdrop");
    let corner = gpui::point(b.origin.x + px(4.), b.origin.y + px(32. + 4.));
    p.drop_at(corner, vec![notes.clone()]);
    assert_eq!(p.other(&v).1, format!("{want} @{}", notes.display()));
    assert!(p.resurrected().is_some(), "a drop isn't a click outside");
    // Nothing reached the composer.
    assert_eq!(p.box_text(), "");
    assert_eq!(p.box_images(), 0);
}

#[test]
fn the_inline_ask_and_the_permission_card_take_no_drop() {
    // The inline card leaves drops to the chat area's drop target (:160,
    // `if (inline …) return`), the composer's (U07c4); the permission card
    // has no drop target (the TS's window then navigates to the file, not
    // mirrored): here it lands nowhere, the composer doesn't take it either.
    let dir = Scratch::new("inline");
    let notes = dir.file("notes.md");
    let mut a = app();
    let mut p = open(&mut a, "ask");
    let v = p.inline();
    let at = p.center("ask-user-question-inline");
    p.drop_at(at, vec![notes.clone()]);
    assert_eq!(p.other(&v), (false, String::new()));
    assert_eq!(p.box_text(), format!("@{} ", notes.display()));
    // Nor would it if a drop reached it (`if (inline …) return`).
    let paths = ExternalPaths(vec![notes.clone()].into());
    let taken =
        p.cx.update(|_, cx| v.update(cx, |v, cx| v.drop_paths(&paths, cx)));
    assert!(!taken);
    assert_eq!(p.other(&v), (false, String::new()));

    let mut a = app();
    let mut p = open(&mut a, "permission");
    let at = p.center("permission-backdrop");
    p.drop_at(at, vec![notes]);
    assert_eq!(p.box_text(), "");
    assert_eq!(p.box_images(), 0);
    assert!(p.cards_permission_up());
}

impl Page<'_> {
    fn cards_permission_up(&mut self) -> bool {
        let cards = self.cards();
        self.cx
            .read(|cx| cards.overlays.read(cx).permission().is_some())
    }
}

/// The composer's own keys (its Enter) are typing too, and a click on the
/// card ends it (prompt-arm.ts, CC 2.1.327).
#[test]
fn an_escape_right_after_the_composer_s_enter_does_not_deny() {
    let mut a = app();
    let mut p = open(&mut a, "");
    let ms = std::time::Duration::from_millis;
    p.focus_box();
    p.typed("go");
    p.cx.executor().advance_clock(ms(1500));
    p.keys("enter");
    p.prompts.event(samples::permission_bash("p1"));
    settle(p.cx);
    p.focus_box();
    p.cx.executor().advance_clock(ms(100));
    p.press("escape");
    assert_eq!(p.prompts.posts(), [], "meant for the box");
    p.cx.executor().advance_clock(ms(600));
    p.press("escape");
    assert_eq!(p.prompts.posts().len(), 1, "past the grace");

    // Typing, a prompt, a click on it: the next Escape is for the prompt.
    p.cx.executor().advance_clock(ms(600));
    p.focus_box();
    p.typed("on");
    p.prompts.event(samples::permission_bash("p2"));
    settle(p.cx);
    let at = p.center("permission-modal");
    p.cx.simulate_click(at, Modifiers::default());
    p.press("escape");
    assert_eq!(p.prompts.posts().len(), 2, "denied at once");
}

/// The rail's "review" (PermissionPending.tsx) focuses the docked card,
/// where an Enter answers nothing.
#[test]
fn the_rail_s_review_focuses_the_docked_card_itself() {
    let mut a = app();
    let mut p = open(&mut a, "");
    let mut req = samples::permission_bash("p1");
    req["nonBlocking"] = json!(true);
    p.prompts.event(req);
    settle(p.cx);
    let cards = p.cards();
    let card =
        p.cx.read(|cx| cards.docked_permission.read(cx).view().cloned())
            .expect("the docked card");
    // So does Tab from the message box (GF1127).
    let composer = p.composer();
    let message = p.cx.read(|cx| composer.read(cx).focus_handle(cx));
    p.cx.update(|window, cx| window.focus(&message, cx));
    settle(p.cx);
    p.press("tab");
    let on =
        p.cx.update(|window, cx| card.read(cx).docked_handle().is_focused(window));
    assert!(on, "Tab");
    p.cx.update(|window, cx| window.focus(&message, cx));
    settle(p.cx);
    p.cx.update(|window, cx| cards.focus_permission(true, window, cx));
    settle(p.cx);
    let on =
        p.cx.update(|window, cx| card.read(cx).docked_handle().is_focused(window));
    assert!(on);
    p.press("enter");
    assert_eq!(p.prompts.posts(), []);
}

/// GF637: the digits and arrows meant for a question that stands in for a
/// `confirm()` don't answer the reopened one behind it, nor take the focus.
#[test]
fn a_reopened_question_leaves_the_keys_to_the_dialog_over_it() {
    let mut a = app();
    let mut p = open(&mut a, "");
    p.shell.update(p.cx, |s, cx| {
        s.set_workspaces_data(Arc::new(FixtureWorkspacesData::demo()), cx)
    });
    let ws = p.cx.read(|cx| {
        let shell = p.shell.read(cx);
        shell.state().active_workspace().unwrap().id.clone()
    });
    let v = p.reopen();
    p.keys("2");
    let answer = (p.picked(&v), p.at(&v));
    assert_eq!(answer.0, ["In memory"]);
    for (card, tile) in [("confirm-card", false), ("ws-menu-confirm", true)] {
        if tile {
            p.shell
                .update(p.cx, |s, cx| s.open_workspace_menu(&ws, (28., 60.), cx));
            settle(p.cx);
            p.click("ws-menu-delete");
        } else {
            p.shell
                .update(p.cx, |s, cx| s.update_state(cx, |s| s.close_all_tabs()));
            settle(p.cx);
        }
        assert!(p.cx.debug_bounds(card).is_some(), "{card}");
        let focus = p.cx.update(|window, cx| window.focused(cx));
        assert!(focus.is_some() && !p.within(&v), "{card}");
        for key in ["1", "down", "up"] {
            p.keys(key);
            assert_eq!((p.picked(&v), p.at(&v)), answer, "{card}: {key}");
            let now = p.cx.update(|window, cx| window.focused(cx));
            assert!(now == focus, "{card}: {key} moved the focus");
        }
        p.keys("escape");
        assert!(p.cx.debug_bounds(card).is_none(), "{card} answered");
        assert!(p.resurrected().is_some(), "{card}");
    }
}

/// GF221: a reopened question goes with the page, and reopens empty.
#[test]
fn a_reopened_question_ends_when_the_chat_page_is_left() {
    let mut app = app();
    let mut p = open(&mut app, "");
    let v = p.reopen();
    p.click("ask-option-1");
    assert!(!p.picked(&v).is_empty());
    let shell = p.shell.clone();
    let chat = p.cx.read(|cx| shell.read(cx).state().route().clone());
    for to in [claudius_app::route::Route::Usage, chat] {
        shell.update(p.cx, |s, cx| s.navigate(to, cx));
        settle(p.cx);
        assert!(p.resurrected().is_none());
    }
    let v = p.reopen();
    assert!(p.picked(&v).is_empty());
}
