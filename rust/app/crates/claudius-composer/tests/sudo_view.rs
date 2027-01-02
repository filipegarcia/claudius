//! The sudo card (U22g4) and the Tab ring through the composer's text
//! fields (U22i1b), headless under gpui-kit's `Root` (its Tab / Shift-Tab,
//! as the app's windows).
//!
//! - SudoPasswordModal (PromptInput.tsx:2495-2583) disables its field and
//!   its Run button while the command is in flight (`disabled={running}`,
//!   :2547, :2569), and is a modal dialog: a `fixed inset-0` layer, so
//!   nothing under it can be reached. The native card is inline, so it
//!   keeps Tab and Shift-Tab inside itself.
//! - gpui-base binds Tab and Shift-Tab to indent and outdent in a
//!   multi-line editor (U22i1). The composer draws two text fields: the
//!   box, which handles its own keys (Tab leaves it, or completes a
//!   picker), and the card's single-line password field. Each lap below
//!   fails on a press that leaves the focus where it was.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::Role;
use claudius_a11y::probe::{self, Snapshot};
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, ComposerView, SessionCall};
use claudius_gpui_theme::ThemeName;
use futures::channel::{mpsc, oneshot};
use gpui::{
    AppContext as _, Entity, FocusHandle, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke,
    Modifiers, TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::Value;

const S1: &str = "sudo-s1";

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

/// The fixture composer, but a `!` command's request stays in flight until
/// the test lets it go (`bashRunning`).
struct Held {
    inner: Arc<FixtureComposer>,
    bash: Mutex<Vec<(FetchRequest, oneshot::Sender<FetchOutcome>)>>,
}

impl Held {
    fn new() -> Arc<Held> {
        Arc::new(Held {
            inner: FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None),
            bash: Mutex::new(Vec::new()),
        })
    }

    /// The bodies of the `!` commands sent so far.
    fn posts(&self) -> Vec<String> {
        self.bash
            .lock()
            .unwrap()
            .iter()
            .map(|(r, _)| r.body.clone().unwrap_or_default())
            .collect()
    }

    /// The commands in flight finish.
    fn finish_bash(&self) {
        for (_, tx) in self.bash.lock().unwrap().drain(..) {
            let _ = tx.send(FetchOutcome::Response {
                status: 200,
                body: "{}".into(),
            });
        }
    }
}

impl ComposerTarget for Held {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.inner.read(session_id, f)
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }

    fn call(&self, session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        self.inner.call(session_id, call)
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        if req.url.ends_with("/bash") {
            let (tx, rx) = oneshot::channel();
            self.bash.lock().unwrap().push((req, tx));
            return rx;
        }
        self.inner.fetch(req)
    }
}

/// The composer under gpui-kit's `Root`, bound to `S1`, its box focused.
fn open(app: &mut TestAppContext, target: Arc<Held>) -> (Entity<ComposerView>, VisualTestContext) {
    probe::enable();
    let target: Arc<dyn ComposerTarget> = target;
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| ComposerView::new(target, ThemeName::Dark, window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(900.), px(700.)));
    view.update_in(&mut cx, |v, window, cx| v.set_session(Some(S1), window, cx));
    settle(&mut cx);
    assert_eq!(at(&view, &mut cx), "box", "the box takes the focus");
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

fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    settle(cx);
}

/// A key's press and release (GPUI clicks a focused control on the
/// release).
fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
}

fn typed(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    settle(cx);
}

fn send(cx: &mut VisualTestContext, text: &str) {
    typed(cx, text);
    keys(cx, "enter");
}

/// A click in the middle of the probed element `id`.
fn click(cx: &mut VisualTestContext, id: &str) {
    let b = node(cx, id).bounds.expect("drawn");
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn node(cx: &mut VisualTestContext, id: &str) -> Snapshot {
    cx.update(|window, _| probe::find(window, id))
        .unwrap_or_else(|| panic!("{id} is probed"))
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn focused(cx: &mut VisualTestContext) -> Option<FocusHandle> {
    cx.update(|window, cx| window.focused(cx))
}

/// A stop of the Tab ring: its focus handle, and what it is.
type Stop = (FocusHandle, &'static str);

/// What holds the focus: the "box", the card's "password" field, the
/// "card" itself (no control of it), or a "control" (a button: GPUI keeps
/// a pressable's focus handle to itself, so the tests tell the buttons
/// apart by their handles and by what a press on each does).
fn at(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> &'static str {
    cx.update(|window, cx| {
        let v = view.read(cx);
        if v.focus_handle(cx).is_focused(window) {
            "box"
        } else if v.sudo_input().read(cx).focus_handle(cx).is_focused(window) {
            "password"
        } else if v.sudo_focus().is_focused(window) {
            "card"
        } else if window.focused(cx).is_some() {
            "control"
        } else {
            "nothing"
        }
    })
}

/// Whether the focus is on the card or inside it.
fn in_card(view: &Entity<ComposerView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| view.read(cx).sudo_focus().contains_focused(window, cx))
}

fn kinds(lap: &[Stop]) -> Vec<&'static str> {
    lap.iter().map(|(_, kind)| *kind).collect()
}

/// Presses `key` until the focus is back where it began, and returns the
/// stops on the way (the last is the start). A press that leaves the focus
/// where it was is a field that keeps the key: the trap this looks for.
#[track_caller]
fn lap(view: &Entity<ComposerView>, cx: &mut VisualTestContext, key: &str) -> Vec<Stop> {
    let start = focused(cx).expect("a focused stop");
    let mut stops: Vec<Stop> = Vec::new();
    loop {
        let before = focused(cx);
        keys(cx, key);
        let now = focused(cx).expect("a focused stop");
        assert!(
            Some(&now) != before.as_ref(),
            "{key} stays on the {}, after {:?}",
            at(view, cx),
            kinds(&stops)
        );
        assert!(
            stops.iter().all(|(h, _)| *h != now),
            "{key}: a stop twice before the ring closes: {:?}",
            kinds(&stops)
        );
        let done = now == start;
        stops.push((now, at(view, cx)));
        if done {
            return stops;
        }
        assert!(stops.len() < 60, "{key}: the ring does not close");
    }
}

/// A Shift-Tab lap visits the Tab lap's stops in the opposite order (both
/// end on the stop they began on).
#[track_caller]
fn assert_mirrored(forth: &[Stop], back: &[Stop]) {
    let (start, inner) = forth.split_last().expect("a lap");
    let mut mirrored: Vec<Stop> = inner.iter().rev().cloned().collect();
    mirrored.push(start.clone());
    assert_eq!(kinds(back), kinds(&mirrored), "Shift-Tab is Tab backwards");
    assert!(
        back.iter().map(|s| &s.0).eq(mirrored.iter().map(|s| &s.0)),
        "Shift-Tab visits the same stops backwards"
    );
}

// ------------------------------------------------------ the card's trap

#[test]
fn tab_and_shift_tab_stay_inside_the_sudo_card() {
    let mut app = app();
    let t = Held::new();
    let (view, mut cx) = open(&mut app, t.clone());
    let cx = &mut cx;
    // A draft's worth of stops under the card: a turn running with a
    // queued message, so the paperclip, the box, Queue and Stop are there.
    send(cx, "running");
    send(cx, "alpha");
    send(cx, "!sudo whoami");
    assert!(drawn(cx, "composer-sudo-modal"));
    assert!(node(cx, "composer-sudo-modal").modal());
    // The field has the focus (its mount). Forwards: two buttons, and the
    // field again; never the queue row, the paperclip or the box.
    assert_eq!(at(&view, cx), "password");
    typed(cx, "hunter2");
    let forth = lap(&view, cx, "tab");
    assert_eq!(kinds(&forth), ["control", "control", "password"]);
    let back = lap(&view, cx, "shift-tab");
    assert_eq!(kinds(&back), ["control", "control", "password"]);
    assert_mirrored(&forth, &back);
    // Every stop on the way was in the card.
    for key in ["tab", "tab", "tab", "shift-tab", "shift-tab", "shift-tab"] {
        keys(cx, key);
        assert!(in_card(&view, cx), "{key} left the card");
    }
    assert_eq!(at(&view, cx), "password");
    // Neither key typed into the field or the box.
    let (password, draft) = cx.update(|_, cx| {
        let v = view.read(cx);
        (
            v.sudo_input().read(cx).value().to_string(),
            v.editor().read(cx).value().to_string(),
        )
    });
    assert_eq!(password, "hunter2");
    assert_eq!(draft, "!sudo whoami", "the command stays in the box");
    // The stop before the field is Run: Enter on it sends once and closes
    // the card.
    keys(cx, "shift-tab");
    assert_eq!(focused(cx).as_ref(), Some(&forth[1].0));
    press(cx, "enter");
    assert_eq!(
        t.posts(),
        [r#"{"command":"sudo whoami","sudoPassword":"hunter2"}"#]
    );
    assert!(!drawn(cx, "composer-sudo-modal"));
    t.finish_bash();
    settle(cx);
    // And the stop after the field is Cancel.
    cx.update(|window, cx| {
        let f = view.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    send(cx, "!sudo id");
    assert_eq!(at(&view, cx), "password");
    keys(cx, "tab");
    press(cx, "space");
    assert!(!drawn(cx, "composer-sudo-modal"), "Cancel closes the card");
    assert_eq!(t.posts().len(), 0, "nothing more was sent");
}

// ------------------------------------------------- Run while it is running

#[test]
fn run_and_the_field_are_disabled_while_a_command_runs() {
    let mut app = app();
    let t = Held::new();
    let (view, mut cx) = open(&mut app, t.clone());
    let cx = &mut cx;
    // Idle: Run is a button, the field takes the keys.
    send(cx, "!sudo whoami");
    let run = node(cx, "composer-sudo-run");
    assert_eq!(run.role(), Some(Role::Button));
    assert_eq!(run.name(), Some("Run"));
    assert!(run.focusable() && run.clickable() && !run.disabled());
    click(cx, "composer-sudo-cancel");
    assert!(!drawn(cx, "composer-sudo-modal"));
    // A `!` command in flight (`bashRunning`), then the card for another.
    view.update_in(cx, |v, window, cx| {
        v.inject("!sleep 30", window, cx);
        v.submit(window, cx);
    });
    settle(cx);
    assert!(cx.update(|_, cx| view.read(cx).model().bash_running()));
    assert_eq!(t.posts(), [r#"{"command":"sleep 30"}"#]);
    // GF281: the box back in bash mode, its chip's hourglass turns.
    view.update_in(cx, |v, window, cx| v.inject("!ls", window, cx));
    settle(cx);
    assert!(drawn(cx, "composer-bash-spin"));
    view.update_in(cx, |v, window, cx| {
        v.inject("!sudo whoami", window, cx);
        v.submit(window, cx);
    });
    settle(cx);
    assert!(drawn(cx, "composer-sudo-modal"));
    // `{running ? "Running\u{2026}" : "Run"}` and `disabled={running}`
    // (PromptInput.tsx:2567-2574): named, no focus, no press.
    let run = node(cx, "composer-sudo-run");
    assert_eq!(run.role(), Some(Role::Button));
    assert_eq!(run.name(), Some("Running\u{2026}"));
    assert!(run.disabled(), "Run is disabled");
    assert!(!run.focusable(), "no Tab stop");
    assert!(!run.clickable(), "no press");
    assert!(run.in_tree());
    // The field is disabled too (:2547): it takes no focus when the card
    // mounts, the card itself does, so its Tab trap holds.
    assert_eq!(at(&view, cx), "card");
    let password = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).sudo_input().read(cx).value().to_string())
    };
    // The ring in the card is Cancel alone: the disabled field is out of
    // the Tab order, as the TS's disabled `<input>` (T07b2d6f; it was a
    // stop), and Run is not a stop.
    let mut walk = Vec::new();
    for key in ["tab", "tab", "shift-tab", "shift-tab", "tab"] {
        keys(cx, key);
        assert!(in_card(&view, cx), "{key} left the card");
        walk.push(at(&view, cx));
    }
    assert_eq!(walk, ["control"; 5]);
    // A focus on the disabled field (as one it had when the command
    // started): no text goes in, and Enter sends nothing, even with a
    // password in it (`disabled={running}` on the submit button stops the
    // form's implicit submission).
    view.update_in(cx, |v, window, cx| {
        let field = v.sudo_input().read(cx).focus_handle(cx);
        window.focus(&field, cx);
    });
    settle(cx);
    assert_eq!(at(&view, cx), "password");
    typed(cx, "hunter2");
    assert_eq!(password(cx), "", "a disabled field takes no text");
    view.update_in(cx, |v, window, cx| {
        v.sudo_input()
            .clone()
            .update(cx, |s, cx| s.set_value("hunter2", window, cx));
    });
    settle(cx);
    keys(cx, "enter");
    assert_eq!(t.posts().len(), 1, "Enter sends no second command");
    assert!(drawn(cx, "composer-sudo-modal"));
    // A click on Run sends nothing more either.
    click(cx, "composer-sudo-run");
    assert_eq!(t.posts().len(), 1, "no second command");
    assert!(drawn(cx, "composer-sudo-modal"));
    assert_eq!(password(cx), "hunter2", "nothing took the password");
    // Cancel is not disabled (:2560-2566): Space on it closes the card.
    // (A press on a composer control leaves the focus where it is, a
    // disabled one's too (`keeps_focus`, T07b2d6a): still on the field.)
    assert_eq!(at(&view, cx), "password");
    keys(cx, "tab");
    assert_eq!(at(&view, cx), "control");
    press(cx, "space");
    assert!(!drawn(cx, "composer-sudo-modal"));
    assert_eq!(t.posts().len(), 1);
    t.finish_bash();
    settle(cx);
    assert!(!cx.update(|_, cx| view.read(cx).model().bash_running()));
}

// ------------------------------------------- the ring through the fields

/// U22i1b: the composer's two text fields let Tab and Shift-Tab through.
/// The whole ring is walked both ways, with a queue strip, a draft and a
/// keyword hint drawn, then again through the sudo card.
#[test]
fn tab_laps_the_composer_s_ring_both_ways_through_its_fields() {
    let mut app = app();
    let t = Held::new();
    let (view, mut cx) = open(&mut app, t.clone());
    let cx = &mut cx;
    send(cx, "running");
    send(cx, "alpha");
    send(cx, "beta");
    typed(cx, "run a workflow");
    assert_eq!(at(&view, cx), "box");
    let draft = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).editor().read(cx).value().to_string())
    };
    let forth = lap(&view, cx, "tab");
    assert_eq!(forth.last().map(|s| s.1), Some("box"));
    assert!(
        forth.len() > 10,
        "the queue rows are stops: {}",
        forth.len()
    );
    assert_eq!(draft(cx), "run a workflow", "Tab typed nothing");
    let back = lap(&view, cx, "shift-tab");
    assert_mirrored(&forth, &back);
    assert_eq!(draft(cx), "run a workflow", "Shift-Tab typed nothing");
    // The box is the ring's one text field.
    assert_eq!(kinds(&forth).iter().filter(|k| **k == "box").count(), 1);
    assert!(kinds(&forth).iter().all(|k| *k == "box" || *k == "control"));
    // The only multi-line field the composer draws is the box; the card's
    // field is a single-line password input.
    let fields = |cx: &mut VisualTestContext| {
        let mut roles = cx.update(|window, _| {
            probe::fields(window)
                .iter()
                .filter_map(|f| f.role())
                .map(|r| format!("{r:?}"))
                .collect::<Vec<_>>()
        });
        roles.sort();
        roles
    };
    assert_eq!(fields(cx), ["MultilineTextInput"]);
    keys(cx, "cmd-a");
    keys(cx, "backspace");
    send(cx, "!sudo whoami");
    assert_eq!(fields(cx), ["MultilineTextInput", "PasswordInput"]);
    assert_eq!(at(&view, cx), "password");
    let forth = lap(&view, cx, "tab");
    let back = lap(&view, cx, "shift-tab");
    assert_eq!(kinds(&forth), ["control", "control", "password"]);
    assert_mirrored(&forth, &back);
}

/// U03f: the sudo password input paints `focus:border-[var(--accent)]` while
/// focused and enabled, and falls back to `--border` when unfocused or
/// disabled (`PromptInput.tsx:2554`).
#[test]
fn sudo_input_border_tracks_focus_and_disabled_state() {
    let mut app = app();
    let t = Held::new();
    let (view, mut cx) = open(&mut app, t.clone());
    let cx = &mut cx;

    let tokens = claudius_theme::Theme::of(ThemeName::Dark).palette;
    let accent = claudius_gpui_theme::hsla(tokens.accent);
    let border = claudius_gpui_theme::hsla(tokens.border);
    let current = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| view.read(cx).sudo_input_border(window, cx))
    };

    // Opens with focus on the password field -> accent border.
    send(cx, "!sudo whoami");
    assert!(drawn(cx, "composer-sudo-input"));
    assert_eq!(at(&view, cx), "password");
    assert_eq!(current(cx), accent);

    // Tab moves focus to Cancel -> border returns to `--border`.
    keys(cx, "tab");
    assert_eq!(at(&view, cx), "control");
    assert_eq!(current(cx), border);

    // Shift-Tab returns focus to the password field -> back to `--accent`.
    keys(cx, "shift-tab");
    assert_eq!(at(&view, cx), "password");
    assert_eq!(current(cx), accent);

    // Close, start a background `!` command (`running = true`), and reopen.
    click(cx, "composer-sudo-cancel");
    view.update_in(cx, |v, window, cx| {
        v.inject("!sleep 30", window, cx);
        v.submit(window, cx);
    });
    settle(cx);
    view.update_in(cx, |v, window, cx| {
        v.inject("!sudo whoami", window, cx);
        v.submit(window, cx);
    });
    settle(cx);
    assert!(drawn(cx, "composer-sudo-input"));
    // Disabled while running -> `--border`. Tab passes it by (T07b2d6f),
    // and a focus on it still leaves it `--border`.
    assert_eq!(current(cx), border);
    keys(cx, "tab");
    assert_eq!(at(&view, cx), "control");
    assert_eq!(current(cx), border);
    view.update_in(cx, |v, window, cx| {
        let field = v.sudo_input().read(cx).focus_handle(cx);
        window.focus(&field, cx);
    });
    settle(cx);
    assert_eq!(at(&view, cx), "password");
    assert_eq!(current(cx), border);

    t.finish_bash();
    settle(cx);
}

// ---- U21p: cc-parity-2.1.280-invisible-unicode-paste, the `!` path ----------

/// Spec :104-145: a `!` command typed with a zero-width space (not
/// pasted) is run without it (`submitBash` strips too), and the footer
/// notice says how many went (PromptInput.tsx:918-930, :1311-1316).
#[test]
fn cc_2_1_280_a_bang_command_runs_stripped_and_the_footer_says_so() {
    let mut app = app();
    let t = Held::new();
    let (view, mut cx) = open(&mut app, t.clone());
    let cx = &mut cx;
    assert!(!drawn(cx, "composer-invisible-notice"));
    send(cx, "!echo \u{200b}ok");
    assert_eq!(t.posts(), [r#"{"command":"echo ok"}"#]);
    assert!(drawn(cx, "composer-invisible-notice"));
    assert_eq!(
        cx.update(|_, cx| view.read(cx).model().invisible_notice().map(str::to_owned)),
        Some("Removed 1 hidden character".to_owned())
    );
}
