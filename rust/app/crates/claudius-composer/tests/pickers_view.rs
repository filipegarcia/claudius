//! The pickers in a headless GPUI window (`TestAppContext`, CoreText) over
//! the fixture target: `/` opens the slash commands (the registry and the
//! session's SDK commands), typing filters, ↑ / ↓ / Tab / Enter / Escape
//! as the TS, a pick inserts; `@` lists the fixture's files and agents and
//! shows a failed search; `:smi` offers shortcodes; the setting turns emoji
//! completion off; Enter with a picker open picks instead of sending.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_chat::TranscriptChange;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::script::Script;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::model::Menu;
use claudius_composer::{ComposerTarget, ComposerView, SessionCall};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::UnboundedReceiver;
use futures::channel::oneshot;
use gpui::{
    AppContext as _, Context, Entity, Focusable as _, IntoElement, Modifiers, ParentElement as _,
    Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const S1: &str = "pickers-s1";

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

/// The composer at the bottom of the window, as the chat route stacks it
/// under the transcript (the panels open above it).
struct Host(Entity<ComposerView>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .child(self.0.clone())
    }
}

fn open<'a>(
    app: &'a mut TestAppContext,
    fx: &Arc<FixtureComposer>,
) -> (Entity<ComposerView>, &'a mut VisualTestContext) {
    let target: Arc<dyn ComposerTarget> = fx.clone();
    let (host, cx) = app.add_window_view(|window, cx| {
        Host(cx.new(|cx| ComposerView::new(target, ThemeName::Dark, window, cx)))
    });
    let view = cx.update(|_, cx| host.read(cx).0.clone());
    cx.simulate_resize(size(px(900.), px(700.)));
    view.update_in(cx, |v, window, cx| v.set_session(Some(S1), window, cx));
    settle(cx);
    (view, cx)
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

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn editor_text(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| view.read(cx).editor().read(cx).value().to_string())
}

fn menu(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> Option<Menu> {
    cx.update(|_, cx| view.read(cx).model().menu())
}

/// The open picker's row labels and highlight.
fn rows(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> (Vec<String>, usize) {
    match menu(view, cx) {
        Some(Menu::Slash(m)) => (
            m.rows.iter().map(|r| r.suggestion.name.clone()).collect(),
            m.hi,
        ),
        Some(Menu::SlashArg(m)) => (
            m.rows.iter().map(|r| r.value.clone()).collect(),
            m.hi.unwrap_or(0),
        ),
        Some(Menu::At(m)) => (m.rows.iter().map(|r| r.label().to_owned()).collect(), m.hi),
        Some(Menu::Emoji(m)) => (m.rows.iter().map(|r| r.0.to_owned()).collect(), m.hi),
        None => (Vec::new(), 0),
    }
}

fn sent(fx: &FixtureComposer) -> usize {
    let mut n = 0;
    fx.read(S1, &mut |s| n = s.messages.len());
    n
}

#[test]
fn a_slash_opens_the_commands_and_typing_filters_them() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    assert!(!drawn(cx, "composer-slash-picker"));
    typed(cx, "/");
    assert!(drawn(cx, "composer-slash-picker"));
    assert!(drawn(cx, "composer-slash-row-0"));
    let (names, hi) = rows(&view, cx);
    assert_eq!((names.len(), hi), (16, 0));
    assert_eq!(names[0], "clear");
    // The session's SDK commands (the fixture's `supportedCommands()`).
    typed(cx, "dep");
    assert_eq!(editor_text(&view, cx), "/dep");
    let (names, _) = rows(&view, cx);
    assert_eq!(names[0], "deploy");
    let Some(Menu::Slash(m)) = menu(&view, cx) else {
        panic!("the slash picker")
    };
    assert_eq!(m.rows[0].name[0], ("dep".to_owned(), true));
    assert_eq!(
        m.rows[0].suggestion.args_hint.as_deref(),
        Some("<staging|production>")
    );
    typed(cx, "zzz");
    assert!(!drawn(cx, "composer-slash-picker"));
}

#[test]
fn arrows_enter_and_escape_drive_the_slash_picker() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "/re");
    let (names, _) = rows(&view, cx);
    keys(cx, "down");
    assert_eq!(rows(&view, cx).1, 1);
    keys(cx, "up");
    keys(cx, "up");
    assert_eq!(rows(&view, cx).1, names.len() - 1);
    keys(cx, "down");
    // Escape closes it; the text stays.
    keys(cx, "escape");
    assert!(menu(&view, cx).is_none());
    assert_eq!(editor_text(&view, cx), "/re");
    // An edit brings it back; Enter on a leading `/word` runs the top
    // (confident) match instead of sending.
    typed(cx, "s");
    let top = rows(&view, cx).0[0].clone();
    keys(cx, "enter");
    assert_eq!(editor_text(&view, cx), format!("/{top} "));
    assert!(menu(&view, cx).is_none());
    assert_eq!(sent(&fx), 0);
}

#[test]
fn tab_inserts_a_command_mid_prompt_and_enter_still_sends() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "please /comp");
    assert!(drawn(cx, "composer-slash-picker"));
    keys(cx, "tab");
    assert_eq!(editor_text(&view, cx), "please /compact ");
    typed(cx, "now /comp");
    keys(cx, "enter");
    assert_eq!(editor_text(&view, cx), "");
    assert!(sent(&fx) > 0);
}

#[test]
fn a_click_picks_a_command() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "/co");
    let second = rows(&view, cx).0[1].clone();
    click(cx, "composer-slash-row-1");
    assert_eq!(editor_text(&view, cx), format!("/{second} "));
}

#[test]
fn an_at_lists_the_fixtures_files_and_a_pick_inserts_the_path() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "look at @slash");
    assert!(drawn(cx, "composer-at-picker"));
    let (names, _) = rows(&view, cx);
    assert_eq!(
        names,
        [
            "rust/app/crates/claudius-composer/src/slash.rs",
            "components/chat/SlashCommandPicker.tsx",
            "lib/shared/slash-commands.ts"
        ]
    );
    // The search went with the session's cwd.
    let asked = fx
        .requests()
        .into_iter()
        .any(|(_, url, _)| url == "/api/fs/list?q=slash&limit=50&cwd=%2Fdemo%2Fclaudius");
    assert!(asked);
    keys(cx, "down");
    keys(cx, "down");
    keys(cx, "enter");
    assert_eq!(
        editor_text(&view, cx),
        "look at @lib/shared/slash-commands.ts "
    );
    assert!(!drawn(cx, "composer-at-picker"));
    assert_eq!(sent(&fx), 0);
}

#[test]
fn an_agent_mention_lists_the_sessions_agents() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "@agent-");
    let (names, _) = rows(&view, cx);
    assert_eq!(
        names,
        ["code-reviewer", "docs-writer", "Explore", "general-purpose"]
    );
    typed(cx, "rev");
    keys(cx, "tab");
    assert_eq!(editor_text(&view, cx), "@agent-code-reviewer ");
}

#[test]
fn a_failed_search_shows_the_error_row() {
    let mut app = app();
    let fx = fixture();
    fx.fail_file_search(Some((
        403,
        "Search failed: permission denied \u{2014} can't read this folder (EACCES)",
    )));
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "@src");
    assert!(drawn(cx, "composer-at-search-error"));
    let Some(Menu::At(m)) = menu(&view, cx) else {
        panic!("the @ picker")
    };
    assert_eq!(m.count, "0 files");
    assert!(m.error.unwrap().contains("EACCES"));
    // The search answers again: the next query lists.
    fx.fail_file_search(None);
    typed(cx, "/");
    assert!(!drawn(cx, "composer-at-search-error"));
}

#[test]
fn a_shortcode_offers_emoji_and_a_pick_inserts_it() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "nice :smi");
    assert!(drawn(cx, "composer-emoji-picker"));
    assert_eq!(rows(&view, cx).0[0], "smile");
    keys(cx, "enter");
    assert_eq!(editor_text(&view, cx), "nice \u{1f604} ");
    assert_eq!(sent(&fx), 0);
    // The closing `:` of a known name completes it as typed.
    typed(cx, ":fire:");
    assert_eq!(editor_text(&view, cx), "nice \u{1f604} \u{1f525}");
}

#[test]
fn the_setting_turns_emoji_completion_off() {
    let mut app = app();
    let fx = fixture();
    fx.set_emoji_completion(Some(false));
    let (view, cx) = open(&mut app, &fx);
    assert!(!cx.update(|_, cx| view.read(cx).model().emoji_completion_enabled()));
    typed(cx, ":smi");
    assert!(!drawn(cx, "composer-emoji-picker"));
    typed(cx, "le:");
    assert_eq!(editor_text(&view, cx), ":smile:");
}

#[test]
fn the_setting_turns_the_editor_s_spellcheck_off() {
    // cc-parity-2.1.237-settings-spellcheck: the textarea's
    // `spellCheck={spellcheckEnabled}`, on while the setting is unset.
    let spellcheck = |on: Option<bool>| {
        let mut app = app();
        let fx = fixture();
        fx.set_spellcheck(on);
        let (view, cx) = open(&mut app, &fx);
        cx.update(|_, cx| view.read(cx).editor().read(cx).spellcheck_enabled())
    };
    assert!(spellcheck(None));
    assert!(spellcheck(Some(true)));
    assert!(!spellcheck(Some(false)));
}

#[test]
fn the_sessions_init_reaches_an_open_picker() {
    let mut app = app();
    let fx = fixture();
    // A ready session whose init (its command names, its folder) lands
    // after the bind.
    let ready = EventLine {
        at: 1.0,
        data: json!({"type": "ready", "sessionId": S1}).to_string(),
    };
    let init = EventLine {
        at: 2.0,
        data: json!({"type": "sdk", "message": {
            "type": "system", "subtype": "init", "uuid": "i1",
            "slash_commands": ["triage-inbox"], "cwd": "/work/elsewhere",
        }})
        .to_string(),
    };
    fx.transcripts().insert_streaming(S1, &[ready], vec![init]);
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "/triage");
    assert_eq!(editor_text(&view, cx), "/triage");
    assert!(!rows(&view, cx).0.iter().any(|n| n == "triage-inbox"));
    assert!(fx.transcripts().advance(S1));
    settle(cx);
    assert_eq!(rows(&view, cx).0[0], "triage-inbox");
    // The emoji setting is read again for the new folder.
    assert!(
        fx.requests()
            .iter()
            .any(|(m, u, _)| m == "GET" && u == "/api/settings?scope=user&cwd=%2Fwork%2Felsewhere")
    );
}

// ---- cc-parity-2.1.300-recall-no-picker (U21p) -------------------------

const MENTION_PROMPT: &str = "explain what this file exports: @lib/foo.ts";

/// The session's transcript: the spec's `PRELUDE`, its replayed prompt
/// (and reply), `replay_done`. The `@` search offers the spec's two files,
/// so a file menu that opened would have rows to pick.
fn recalled(prompt: &str, reply: Option<&str>) -> Arc<FixtureComposer> {
    let transcripts = Arc::new(FixtureTranscripts::new());
    let mut s = Script::new(S1, DEMO_START_MS);
    s.ready();
    s.user(prompt);
    if let Some(reply) = reply {
        s.text("msg_a-1", reply);
    }
    s.replay_done();
    let lines = s.lines();
    transcripts.insert(S1, &lines);
    let fx = FixtureComposer::new(transcripts, None);
    fx.seed(S1, lines);
    fx.set_files(&[("lib/foo-bar.ts", false), ("lib/foo.ts", false)]);
    fx
}

/// The texts the composer sent (`SessionCall::Send`), in order.
fn sends(fx: &FixtureComposer) -> Vec<String> {
    fx.calls()
        .into_iter()
        .filter_map(|(_, c)| match c {
            SessionCall::Send { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn wait(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    settle(cx);
}

#[test]
fn a_recalled_mention_opens_no_menu_and_enter_sends_it_as_written() {
    let mut app = app();
    let fx = recalled(
        MENTION_PROMPT,
        Some("`lib/foo.ts` exports `loadFoo` and the `Foo` type."),
    );
    let (view, cx) = open(&mut app, &fx);
    // :243-245: Cmd+Up recalls the replayed prompt.
    click(cx, "composer-input");
    keys(cx, "cmd-up");
    assert_eq!(editor_text(&view, cx), MENTION_PROMPT);
    // :248-251: a search would have landed by now; no file menu opened.
    wait(cx, 400);
    assert_eq!(menu(&view, cx), None);
    assert!(!drawn(cx, "composer-at-picker"));
    // :255-258: Enter sends the recalled text verbatim.
    keys(cx, "enter");
    assert_eq!(sends(&fx), [MENTION_PROMPT]);
    assert_eq!(editor_text(&view, cx), "");
    // The control: the same text typed opens the menu over `@lib/foo.ts`.
    typed(cx, MENTION_PROMPT);
    assert!(drawn(cx, "composer-at-picker"));
    assert_eq!(rows(&view, cx).0, ["lib/foo.ts"]);
}

#[test]
fn a_recalled_slash_command_opens_no_menu_until_it_is_edited() {
    let mut app = app();
    let fx = recalled("/comp", None);
    let (view, cx) = open(&mut app, &fx);
    // :272-277: recalled, and no slash menu over it.
    click(cx, "composer-input");
    keys(cx, "cmd-up");
    assert_eq!(editor_text(&view, cx), "/comp");
    assert_eq!(menu(&view, cx), None);
    assert!(!drawn(cx, "composer-slash-picker"));
    // :278-281: the first real edit brings the menu back, one row picked.
    keys(cx, "end");
    typed(cx, "a");
    assert_eq!(editor_text(&view, cx), "/compa");
    assert!(drawn(cx, "composer-slash-picker"));
    let (names, hi) = rows(&view, cx);
    assert!(names.iter().any(|n| n == "compact"), "{names:?}");
    assert_eq!(hi, 0);
    assert_eq!(sends(&fx), Vec::<String>::new());
}

fn editor_focused(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| {
        view.read(cx)
            .editor()
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    })
}

/// The composer's half of :187-217 (U21p1): a refusal's "Edit & retry"
/// hands the host the refused prompt, which puts it in the box as a
/// recalled prompt (`claudius-app`'s pill host; the click itself is
/// `claudius-chat/tests/a11y_controls.rs`, the whole spec over the shell
/// `claudius-app/tests/transcript_seams.rs`).
#[test]
fn edit_and_retry_on_a_refused_prompt_restores_it_with_no_menu_open() {
    let mut app = app();
    let fx = recalled(MENTION_PROMPT, None);
    let (view, cx) = open(&mut app, &fx);
    // A draft the injection replaces (it can come back with ↑, CC 2.1.295).
    click(cx, "composer-input");
    typed(cx, "half a thought");
    cx.update(|window, cx| window.blur(cx));
    // :208-209: the refused prompt in the box, which takes the focus.
    view.update_in(cx, |v, window, cx| {
        v.inject_recalled(MENTION_PROMPT, Vec::new(), window, cx)
    });
    settle(cx);
    // CC 2.1.334: Edit & retry keeps a non-empty draft and appends the recalled
    // prompt below it, with no menu open over it.
    let expected = format!("half a thought\n{MENTION_PROMPT}");
    assert_eq!(editor_text(&view, cx), expected);
    assert!(editor_focused(&view, cx));
    // :210-211: a search would have landed by now; no file menu opened.
    wait(cx, 400);
    assert_eq!(menu(&view, cx), None);
    assert!(!drawn(cx, "composer-at-picker"));
    // :213-217: End, Enter: sent as written.
    keys(cx, "end");
    keys(cx, "enter");
    assert_eq!(sends(&fx), [expected]);
    assert_eq!(editor_text(&view, cx), "");
    // The control: the same text injected unrecalled (a prefill) opens
    // the menu over `@lib/foo.ts`.
    view.update_in(cx, |v, window, cx| v.inject(MENTION_PROMPT, window, cx));
    settle(cx);
    assert!(drawn(cx, "composer-at-picker"));
    assert_eq!(rows(&view, cx).0, ["lib/foo.ts"]);
}

/// The fixture, but the first send can't reach the server (the spec's
/// `failFirstInput`: the input POST aborted).
struct FailFirstSend {
    fx: Arc<FixtureComposer>,
    sent: Mutex<Vec<String>>,
}

impl ComposerTarget for FailFirstSend {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.fx.read(session_id, f)
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        self.fx.subscribe()
    }

    fn call(&self, session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        if let SessionCall::Send { text, .. } = &call {
            let mut sent = self.sent.lock().unwrap();
            sent.push(text.clone());
            if sent.len() == 1 {
                let (tx, rx) = oneshot::channel();
                let _ = tx.send(json!({"ok": false, "error": "network"}));
                return rx;
            }
        }
        self.fx.call(session_id, call)
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        self.fx.fetch(req)
    }
}

#[test]
fn a_slash_command_restored_after_a_failed_send_opens_no_menu_and_enter_resends_it() {
    let mut app = app();
    let fx = fixture();
    let target = Arc::new(FailFirstSend {
        fx: fx.clone(),
        sent: Mutex::new(Vec::new()),
    });
    let host_target: Arc<dyn ComposerTarget> = target.clone();
    let (host, cx) = app.add_window_view(|window, cx| {
        Host(cx.new(|cx| ComposerView::new(host_target, ThemeName::Dark, window, cx)))
    });
    let view = cx.update(|_, cx| host.read(cx).0.clone());
    cx.simulate_resize(size(px(900.), px(700.)));
    view.update_in(cx, |v, window, cx| v.set_session(Some(S1), window, cx));
    settle(cx);
    // :311-313: `/compact` filled in and sent with the button.
    click(cx, "composer-input");
    typed(cx, "/compact");
    assert!(drawn(cx, "composer-slash-picker"));
    click(cx, "composer-send");
    // :315-318: refused at the network layer, restored as written, with
    // the notice and no slash menu.
    assert_eq!(*target.sent.lock().unwrap(), ["/compact"]);
    assert!(drawn(cx, "composer-send-failed-notice"));
    assert_eq!(editor_text(&view, cx), "/compact");
    wait(cx, 300);
    assert_eq!(menu(&view, cx), None);
    assert!(!drawn(cx, "composer-slash-picker"));
    // :320-324: End, Enter: the same text again, not completed to
    // "/compact ".
    click(cx, "composer-input");
    keys(cx, "end");
    keys(cx, "enter");
    assert_eq!(*target.sent.lock().unwrap(), ["/compact", "/compact"]);
    assert_eq!(sends(&fx), ["/compact"]);
}

/// The auto-repeat of a key still down.
fn hold(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_event(gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
        is_held: true,
        prefer_character_input: false,
    });
    settle(cx);
}

#[test]
fn enter_kept_down_after_a_pick_sends_nothing() {
    // CC 2.1.330: the key that picked repeats while it is down.
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "see :smile");
    keys(cx, "enter");
    let picked = editor_text(&view, cx);
    assert!(!picked.contains(":smile"), "{picked}");
    for _ in 0..3 {
        hold(cx, "enter");
    }
    assert_eq!((sent(&fx), editor_text(&view, cx)), (0, picked.clone()));
    // Shift+Enter's repeats still break lines.
    hold(cx, "shift-enter");
    hold(cx, "shift-enter");
    assert_eq!(editor_text(&view, cx), format!("{picked}\n\n"));
    // A press of its own sends.
    keys(cx, "enter");
    assert_eq!(sent(&fx), 1);
}

// ---- the caret, the argument menus, the toast --------------------------

#[test]
fn the_mention_and_command_menus_close_when_the_caret_leaves_their_token() {
    let mut app = app();
    let fx = fixture();
    fx.set_files(&[("lib/foo.ts", false)]);
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "see @lib");
    wait(cx, 400);
    assert!(drawn(cx, "composer-at-picker"));
    // Inside the token it stays; past its `@` it closes.
    keys(cx, "left");
    assert!(drawn(cx, "composer-at-picker"));
    keys(cx, "left left left left");
    assert!(!drawn(cx, "composer-at-picker"));
    keys(cx, "cmd-a backspace");
    typed(cx, "/dep");
    assert!(drawn(cx, "composer-slash-picker"));
    // A selection is off every token.
    keys(cx, "shift-left");
    assert!(!drawn(cx, "composer-slash-picker"));
    assert_eq!(editor_text(&view, cx), "/dep");
}

#[test]
fn the_effort_menu_marks_the_sessions_level_and_an_arrowed_enter_runs_it() {
    let mut app = app();
    let fx = fixture();
    let ready = EventLine {
        at: 1.0,
        data: json!({"type": "ready", "sessionId": S1}).to_string(),
    };
    let init = EventLine {
        at: 2.0,
        data: json!({"type": "sdk", "message": {
            "type": "system", "subtype": "init", "uuid": "i1", "effort": "high",
        }})
        .to_string(),
    };
    fx.transcripts()
        .insert_streaming(S1, &[ready, init], Vec::new());
    let (view, cx) = open(&mut app, &fx);
    typed(cx, "/effort ");
    let Some(Menu::SlashArg(m)) = menu(&view, cx) else {
        panic!("the argument menu")
    };
    let current: Vec<&str> = m
        .rows
        .iter()
        .filter(|r| r.current)
        .map(|r| r.value.as_str())
        .collect();
    assert_eq!(current, ["high"]);
    keys(cx, "down");
    let (names, hi) = rows(&view, cx);
    let picked = names[hi].clone();
    keys(cx, "enter");
    assert_eq!(editor_text(&view, cx), "");
    let said = format!("{:?}", (fx.calls(), fx.requests()));
    assert!(said.contains(&format!("{picked:?}")), "{picked} in {said}");
}

#[test]
fn a_toast_goes_away_after_its_time() {
    let mut app = app();
    let fx = fixture();
    let (view, cx) = open(&mut app, &fx);
    let shown =
        |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).toast().map(str::to_owned));
    view.update(cx, |v, cx| v.show_toast("one", cx));
    wait(cx, 2000);
    // A newer toast has its own whole time.
    view.update(cx, |v, cx| v.show_toast("two", cx));
    wait(cx, 2000);
    assert_eq!(shown(cx).as_deref(), Some("two"));
    wait(cx, 300);
    assert_eq!(shown(cx), None);
    view.update(cx, |v, cx| v.show_toast_for("warning", 6000., cx));
    wait(cx, 5900);
    assert_eq!(shown(cx).as_deref(), Some("warning"));
    wait(cx, 200);
    assert_eq!(shown(cx), None);
}

/// GF104: until a row is arrowed to, the argument menu marks the first as
/// the one Tab inserts.
#[test]
fn the_argument_menu_hints_at_tab_until_a_row_is_picked() {
    let mut app = app();
    let (_, cx) = open(&mut app, &fixture());
    typed(cx, "/color ");
    assert!(drawn(cx, "slash-arg-tab-hint"));
    keys(cx, "down");
    assert!(!drawn(cx, "slash-arg-tab-hint"));
}
