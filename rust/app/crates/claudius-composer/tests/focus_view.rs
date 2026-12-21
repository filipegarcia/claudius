//! The composer's focus rules (U07f) and its pickers' window keys (U07h)
//! in a headless GPUI window (`TestAppContext`, CoreText), next to a plain
//! focusable element (the transcript, a button: `document.body`'s
//! stand-in) and another text field:
//!
//! - the box takes focus on the next frame when the bound session becomes
//!   ready, when a ready one is bound, and when the window regains focus;
//!   not from another text field, not on a disabled box, not while
//!   unmounted; the become-ready one not under a permission card (the
//!   window's one still: mirrored); ready flipping back before the frame
//!   cancels it;
//! - a send, the hidden-characters hold, an undelivered send put back,
//!   an injection and a pick focus the box; the sudo field takes focus
//!   when its card shows (not after);
//! - an open slash / `@` / emoji picker takes ↑ / ↓ / Enter / Tab / Escape
//!   with the focus elsewhere, as it does with it, and nobody else sees
//!   them; without a picker (or with the composer unmounted) the keys go
//!   where they did.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::focus::{HostFocus, Pending};
use claudius_composer::model::Menu;
use claudius_composer::{ComposerTarget, ComposerView, SessionCall};
use claudius_gpui_theme::ThemeName;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::channel::oneshot;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, Keystroke, ParentElement as _, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use serde_json::{Value, json};

const S1: &str = "focus-s1";
const S2: &str = "focus-s2";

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

/// The fixture target with the session's `ready` under the test's
/// control: a flip is announced on the change feed, as the live chat's
/// snapshot would be. A send can be held for the test to answer.
struct Gate {
    inner: Arc<FixtureComposer>,
    ready: AtomicBool,
    feeds: Mutex<Vec<UnboundedSender<TranscriptChange>>>,
    hold: AtomicBool,
    held: Mutex<Option<oneshot::Sender<Value>>>,
}

impl Gate {
    fn new(ready: bool) -> Arc<Gate> {
        Arc::new(Gate {
            inner: FixtureComposer::new(Arc::new(FixtureTranscripts::new()), None),
            ready: AtomicBool::new(ready),
            feeds: Mutex::new(Vec::new()),
            hold: AtomicBool::new(false),
            held: Mutex::new(None),
        })
    }

    /// The sends from here on wait for [`Self::answer_send`].
    fn hold_sends(&self) {
        self.hold.store(true, Ordering::SeqCst);
    }

    /// The held send's promise settles with `v`.
    fn answer_send(&self, v: Value, cx: &mut VisualTestContext) {
        let tx = self.held.lock().unwrap().take().expect("a held send");
        tx.send(v).ok();
        cx.run_until_parked();
    }

    fn set_ready(&self, ready: bool, cx: &mut VisualTestContext) {
        self.ready.store(ready, Ordering::SeqCst);
        for id in [S1, S2] {
            for f in self.feeds.lock().unwrap().iter() {
                f.unbounded_send(TranscriptChange {
                    session_id: id.into(),
                })
                .ok();
            }
        }
        // The change lands; no frame yet.
        cx.run_until_parked();
    }
}

impl ComposerTarget for Gate {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let ready = self.ready.load(Ordering::SeqCst);
        self.inner.read(session_id, &mut |s| {
            let mut s = s.clone();
            s.ready = ready;
            f(&s);
        })
    }

    fn subscribe(&self) -> UnboundedReceiver<TranscriptChange> {
        let (tx, rx) = unbounded();
        self.feeds.lock().unwrap().push(tx);
        rx
    }

    fn call(&self, session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        if self.hold.load(Ordering::SeqCst) && matches!(call, SessionCall::Send { .. }) {
            let (tx, rx) = oneshot::channel();
            *self.held.lock().unwrap() = Some(tx);
            return rx;
        }
        self.inner.call(session_id, call)
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        self.inner.fetch(req)
    }
}

/// A keystroke as `simulate_keystrokes` spells it.
fn label(k: &Keystroke) -> String {
    let m = &k.modifiers;
    let mut s = String::new();
    for (on, name) in [
        (m.control, "ctrl-"),
        (m.alt, "alt-"),
        (m.shift, "shift-"),
        (m.platform, "cmd-"),
    ] {
        if on {
            s.push_str(name);
        }
    }
    s + &k.key
}

/// The window: a plain focusable row (it records the keys that reach
/// it), another text field, and the composer at the bottom (unmounted on
/// request).
struct Host {
    composer: Entity<ComposerView>,
    field: Entity<InputState>,
    plain: FocusHandle,
    mounted: bool,
    seen: Rc<Cell<Vec<String>>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let seen = self.seen.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("plain")
                    .track_focus(&self.plain)
                    .h(px(40.))
                    .on_key_down(move |e: &KeyDownEvent, _, _| {
                        let mut v = seen.take();
                        v.push(label(&e.keystroke));
                        seen.set(v);
                    })
                    .child("plain"),
            )
            .child(Input::new(&self.field))
            .child(div().flex_1())
            .when(self.mounted, |d| d.child(self.composer.clone()))
    }
}

struct Win<'a> {
    host: Entity<Host>,
    view: Entity<ComposerView>,
    cx: &'a mut VisualTestContext,
}

fn open(app: &mut TestAppContext, target: Arc<dyn ComposerTarget>) -> Win<'_> {
    let seen = Rc::new(Cell::new(Vec::new()));
    let (host, cx) = app.add_window_view(|window, cx| Host {
        composer: cx.new(|cx| ComposerView::new(target, ThemeName::Dark, window, cx)),
        field: cx.new(|cx| InputState::new(window, cx)),
        plain: cx.focus_handle(),
        mounted: true,
        seen,
    });
    let view = cx.update(|_, cx| host.read(cx).composer.clone());
    cx.simulate_resize(size(px(900.), px(700.)));
    settle(cx);
    Win { host, view, cx }
}

/// Lets tasks run and draws three frames (each lands the queued focus).
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        frame(cx);
    }
    cx.run_until_parked();
}

/// One frame.
fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

impl Win<'_> {
    fn bind(&mut self, id: Option<&str>) {
        self.view
            .update_in(self.cx, |v, window, cx| v.set_session(id, window, cx));
    }

    fn box_focused(&mut self) -> bool {
        let view = self.view.clone();
        self.cx.update(|window, cx| {
            view.read(cx)
                .editor()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        })
    }

    fn field_focused(&mut self) -> bool {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            host.read(cx)
                .field
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        })
    }

    fn plain_focused(&mut self) -> bool {
        let host = self.host.clone();
        self.cx
            .update(|window, cx| host.read(cx).plain.is_focused(window))
    }

    fn focus_plain(&mut self) {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            let f = host.read(cx).plain.clone();
            window.focus(&f, cx);
        });
        settle(self.cx);
    }

    fn focus_field(&mut self) {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            let f = host.read(cx).field.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        });
        settle(self.cx);
    }

    fn focus_box(&mut self) {
        let view = self.view.clone();
        self.cx.update(|window, cx| {
            let f = view.read(cx).editor().read(cx).focus_handle(cx);
            window.focus(&f, cx);
        });
        settle(self.cx);
    }

    fn pending(&mut self) -> Pending {
        self.cx.read(|cx| self.view.read(cx).pending_focus())
    }

    fn reactivate(&mut self) {
        self.cx.deactivate_window();
        self.cx.update(|window, _| window.activate_window());
        self.cx.run_until_parked();
    }

    fn set_mounted(&mut self, on: bool) {
        self.host.update(self.cx, |h, cx| {
            h.mounted = on;
            cx.notify();
        });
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
        self.cx
            .read(|cx| self.view.read(cx).editor().read(cx).value().to_string())
    }

    fn field_text(&mut self) -> String {
        self.cx
            .read(|cx| self.host.read(cx).field.read(cx).value().to_string())
    }

    fn menu(&mut self) -> Option<Menu> {
        self.cx.read(|cx| self.view.read(cx).model().menu())
    }

    fn hi(&mut self) -> usize {
        match self.menu() {
            Some(Menu::Slash(m)) => m.hi,
            Some(Menu::SlashArg(m)) => m.hi.unwrap_or(usize::MAX),
            Some(Menu::At(m)) => m.hi,
            Some(Menu::Emoji(m)) => m.hi,
            None => usize::MAX,
        }
    }

    /// The keys that reached the plain row, since the last call.
    fn seen(&mut self) -> Vec<String> {
        self.cx.read(|cx| self.host.read(cx).seen.take())
    }
}

// ------------------------------------------------------------- U07f

#[test]
fn the_box_takes_focus_when_the_session_becomes_ready() {
    // PromptInput.tsx:484 `[sessionId, ready]`: ready flips true.
    let mut app = app();
    let gate = Gate::new(false);
    let mut w = open(&mut app, gate.clone());
    w.bind(Some(S1));
    settle(w.cx);
    assert!(!w.box_focused(), "not ready yet");
    w.focus_plain();
    gate.set_ready(true, w.cx);
    assert!(w.box_focused());
    assert!(!w.pending().any());
}

#[test]
fn binding_a_ready_session_focuses_the_box_on_the_next_frame() {
    // The composer's mount, then a session switch while ready: queued in
    // the effect (:497), focused when the frame comes (the test window
    // draws at the end of the update).
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    let editor =
        w.cx.read(|cx| w.view.read(cx).editor().read(cx).focus_handle(cx));
    let queued = |id: &'static str, w: &mut Win<'_>| {
        let editor = editor.clone();
        w.view.update_in(w.cx, |v, window, cx| {
            v.set_session(Some(id), window, cx);
            (v.pending_focus().ready, editor.is_focused(window))
        })
    };
    assert_eq!(queued(S1, &mut w), (true, false), "queued, not yet focused");
    assert!(w.box_focused(), "the frame focused it");
    w.focus_plain();
    assert_eq!(queued(S2, &mut w), (true, false));
    assert!(w.box_focused(), "a switch refocuses");
    // The same pair again: the effect doesn't re-run.
    w.focus_plain();
    assert_eq!(queued(S2, &mut w), (false, false));
    settle(w.cx);
    assert!(w.plain_focused());
}

#[test]
fn a_rerun_that_cannot_focus_cancels_the_queued_frame() {
    // :511 `cancelAnimationFrame(handle)`: the effect re-runs (a switch)
    // while a field has focus, so it queues nothing and the first run's
    // frame is gone, even if the focus leaves the field before the frame.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.focus_plain();
    let (field, plain) = w.cx.read(|cx| {
        let h = w.host.read(cx);
        (h.field.read(cx).focus_handle(cx), h.plain.clone())
    });
    w.view.update_in(w.cx, |v, window, cx| {
        v.set_session(Some(S1), window, cx);
        assert!(v.pending_focus().ready);
        window.focus(&field, cx);
        v.set_session(Some(S2), window, cx);
        assert!(!v.pending_focus().ready, "cancelled");
        window.focus(&plain, cx);
    });
    settle(w.cx);
    assert!(w.plain_focused());
}

#[test]
fn the_box_holding_the_focus_is_no_other_editor() {
    // :491 `ae !== taRef.current`: a re-run with the box focused queues
    // its frame (a no-op focus then), so the first run's frame isn't lost
    // when the focus leaves the box before it.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.focus_plain();
    let (editor, plain) = w.cx.read(|cx| {
        let editor = w.view.read(cx).editor().read(cx).focus_handle(cx);
        (editor, w.host.read(cx).plain.clone())
    });
    w.view.update_in(w.cx, |v, window, cx| {
        v.set_session(Some(S1), window, cx);
        window.focus(&editor, cx);
        v.set_session(Some(S2), window, cx);
        assert!(v.pending_focus().ready, "the box is no other editor");
        window.focus(&plain, cx);
    });
    settle(w.cx);
    assert!(w.box_focused());
}

#[test]
fn unbinding_cancels_the_queued_focus() {
    // Off the chat page the shell binds none and stops drawing the
    // composer: what it queued is cancelled, so coming back into a field
    // doesn't find an old focus waiting.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.host.update(w.cx, |h, cx| {
        h.mounted = false;
        cx.notify();
    });
    w.view.update_in(w.cx, |v, window, cx| {
        v.inject("lifted", window, cx);
        assert!(v.pending_focus().action);
        v.set_session(None, window, cx);
        assert!(!v.pending_focus().any());
    });
    settle(w.cx);
    w.focus_field();
    w.host.update(w.cx, |h, cx| {
        h.mounted = true;
        cx.notify();
    });
    w.bind(Some(S1));
    settle(w.cx);
    assert!(w.field_focused(), "nothing old landed");
}

#[test]
fn the_box_does_not_take_focus_from_another_text_field() {
    // :495 before the frame.
    let mut app = app();
    let gate = Gate::new(false);
    let mut w = open(&mut app, gate.clone());
    w.bind(Some(S1));
    w.focus_field();
    gate.set_ready(true, w.cx);
    assert!(w.field_focused());
    assert!(!w.box_focused());
}

#[test]
fn the_frame_rechecks_for_a_field_that_took_focus_meanwhile() {
    // :508: an editor that opened between the effect and its frame (the
    // session title's rename input) keeps the focus.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.focus_plain();
    let field =
        w.cx.read(|cx| w.host.read(cx).field.read(cx).focus_handle(cx));
    w.view.update_in(w.cx, |v, window, cx| {
        v.set_session(Some(S1), window, cx);
        assert!(v.pending_focus().ready);
        window.focus(&field, cx);
    });
    settle(w.cx);
    assert!(w.field_focused());
    assert!(!w.box_focused());
}

#[test]
fn a_permission_card_stops_the_ready_focus_but_not_the_window_focus() {
    // :504 `document.querySelector("[data-permission-modal]")`; the window
    // `focus` listener (:530) doesn't look (mirrored).
    let mut app = app();
    let gate = Gate::new(false);
    let mut w = open(&mut app, gate.clone());
    let up = Rc::new(Cell::new(true));
    let probe = up.clone();
    w.view.update(w.cx, |v, _| {
        v.set_focus_probe(Rc::new(move |_, _| HostFocus {
            permission_up: probe.get(),
            overlay_open: false,
        }));
    });
    w.bind(Some(S1));
    w.focus_plain();
    gate.set_ready(true, w.cx);
    settle(w.cx);
    assert!(w.plain_focused(), "the card stops it");
    w.reactivate();
    settle(w.cx);
    assert!(w.box_focused(), "the window's focus takes it anyway");
    // With the card gone, become-ready focuses again.
    up.set(false);
    gate.set_ready(false, w.cx);
    w.focus_plain();
    gate.set_ready(true, w.cx);
    settle(w.cx);
    assert!(w.box_focused());
}

#[test]
fn window_activation_refocuses_the_box() {
    // :527–552: Cmd-Tab back puts the caret in the box.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    w.focus_plain();
    w.reactivate();
    assert!(w.box_focused());
    // Deactivating alone doesn't.
    w.focus_plain();
    w.cx.deactivate_window();
    settle(w.cx);
    assert!(w.plain_focused());
}

#[test]
fn window_activation_leaves_another_text_field_focused() {
    // :536–544: the settled `activeElement` is an INPUT.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    w.focus_field();
    w.reactivate();
    settle(w.cx);
    assert!(w.field_focused());
    assert!(!w.box_focused());
}

#[test]
fn window_activation_needs_the_composer_mounted() {
    // :537 `if (!taRef.current) return;`; the listener is the mounted
    // composer's.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    assert!(w.box_focused());
    w.set_mounted(false);
    w.focus_plain();
    w.reactivate();
    assert!(!w.pending().any());
    w.set_mounted(true);
    assert!(w.plain_focused(), "mounting later doesn't take it");
}

#[test]
fn a_disabled_box_takes_no_focus() {
    // `disabled={inputDisabled}` while not ready: `focus()` does nothing.
    let mut app = app();
    let gate = Gate::new(false);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    w.focus_plain();
    w.reactivate();
    settle(w.cx);
    assert!(w.plain_focused());
}

#[test]
fn a_send_and_an_injection_focus_the_box() {
    // :1160 (after a send) and :615 (an injection's frame).
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("hello");
    w.focus_plain();
    w.view.update_in(w.cx, |v, window, cx| v.submit(window, cx));
    settle(w.cx);
    assert!(w.box_focused(), "the Send button's click");
    assert_eq!(w.text(), "");
    w.focus_field();
    w.view
        .update_in(w.cx, |v, window, cx| v.inject("lifted", window, cx));
    settle(w.cx);
    assert!(w.box_focused(), "unconditional: even from a field");
    assert_eq!(w.text(), "lifted");
    // An empty box sends nothing and takes no focus.
    w.view
        .update_in(w.cx, |v, window, cx| v.inject("", window, cx));
    settle(w.cx);
    w.focus_plain();
    w.view.update_in(w.cx, |v, window, cx| v.submit(window, cx));
    settle(w.cx);
    assert!(w.plain_focused());
}

#[test]
fn the_hidden_characters_hold_and_an_undelivered_send_focus_the_box() {
    // :1076 the send held for the review of what was stripped; :1242 an
    // undelivered send put back in the (empty) box.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate.clone());
    w.bind(Some(S1));
    settle(w.cx);
    w.view.update_in(w.cx, |v, window, cx| {
        v.inject("hi\u{202E}there", window, cx)
    });
    settle(w.cx);
    w.focus_plain();
    w.view.update_in(w.cx, |v, window, cx| v.submit(window, cx));
    settle(w.cx);
    assert_eq!(w.text(), "hithere", "held, cleaned");
    assert!(w.box_focused());
    // The send goes out (:1160 focuses), then comes back undelivered with
    // the focus elsewhere.
    gate.hold_sends();
    w.view.update_in(w.cx, |v, window, cx| v.submit(window, cx));
    settle(w.cx);
    assert_eq!(w.text(), "");
    w.focus_plain();
    gate.answer_send(json!({"ok": false, "error": "boom"}), w.cx);
    settle(w.cx);
    assert_eq!(w.text(), "hithere", "put back");
    assert!(w.box_focused());
}

#[test]
fn the_sudo_field_takes_focus_when_its_card_shows() {
    // SudoPasswordModal (PromptInput.tsx:2507): the input takes focus on
    // mount.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("!sudo whoami");
    w.keys("enter");
    assert!(w.cx.debug_bounds("composer-sudo-modal").is_some());
    let view = w.view.clone();
    let sudo_focused = w.cx.update(|window, cx| {
        view.read(cx)
            .sudo_input()
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    });
    assert!(sudo_focused);
    // It's another editor: the window's focus leaves it.
    w.reactivate();
    settle(w.cx);
    assert!(!w.box_focused());
    // On mount only: a later frame leaves the focus where it went.
    w.focus_plain();
    frame(w.cx);
    settle(w.cx);
    assert!(w.plain_focused());
}

// ------------------------------------------------------------- U07h

#[test]
fn an_open_slash_picker_takes_its_keys_with_the_focus_elsewhere() {
    // SlashCommandPicker.tsx:162–217: the window's capture listener.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("/re");
    assert!(matches!(w.menu(), Some(Menu::Slash(_))));
    w.focus_plain();
    w.seen();
    w.keys("down");
    assert_eq!(w.hi(), 1);
    w.keys("up");
    assert_eq!(w.hi(), 0);
    assert!(
        w.seen().is_empty(),
        "`stopPropagation()`: the row never saw them"
    );
    assert!(w.plain_focused(), "arrows don't move focus");
    // Escape closes it; the text stays, the focus too.
    w.keys("escape");
    assert!(w.menu().is_none());
    assert_eq!(w.text(), "/re");
    assert!(w.seen().is_empty());
    assert!(w.plain_focused());
    // Enter on a leading `/word` runs the confident top match and puts
    // the focus back in the box (`insertSlashCommand`'s frame, :1628).
    w.focus_box();
    w.typed("s");
    let top = match w.menu() {
        Some(Menu::Slash(m)) => m.rows[0].suggestion.name.clone(),
        other => panic!("{other:?}"),
    };
    w.focus_plain();
    w.keys("enter");
    assert_eq!(w.text(), format!("/{top} "));
    assert!(w.menu().is_none());
    assert!(w.seen().is_empty());
    assert!(w.box_focused());
}

#[test]
fn tab_picks_mid_prompt_at_the_caret_with_the_focus_elsewhere() {
    // The pick reads `el.selectionStart`, kept across the blur.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("please /comp");
    w.focus_field();
    w.keys("tab");
    assert_eq!(w.text(), "please /compact ");
    assert_eq!(w.field_text(), "", "the field never saw it");
    assert!(w.box_focused());
    // Shift+Tab picks too (`e.key === "Tab"`).
    w.typed("and /comp");
    w.focus_plain();
    w.keys("shift-tab");
    assert_eq!(w.text(), "please /compact and /compact ");
    assert!(w.box_focused());
}

#[test]
fn the_emoji_and_at_pickers_take_their_keys_with_the_focus_elsewhere() {
    // EmojiShortcodePicker.tsx:33–67, AtMentionPicker.tsx:149–183.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("hi :smil");
    assert!(matches!(w.menu(), Some(Menu::Emoji(_))));
    w.focus_plain();
    w.keys("enter");
    assert!(w.menu().is_none());
    assert!(!w.text().contains(":smil"), "{}", w.text());
    assert!(w.seen().is_empty());
    assert!(w.box_focused());
    // Escape on the emoji picker (`preventDefault` + `stopPropagation`).
    w.typed(" :smi");
    assert!(matches!(w.menu(), Some(Menu::Emoji(_))));
    w.focus_plain();
    w.keys("escape");
    assert!(w.menu().is_none());
    assert!(w.seen().is_empty());
    assert!(w.plain_focused());
    // The `@` picker over the fixture's files.
    w.focus_box();
    w.typed(" @slash");
    assert!(matches!(w.menu(), Some(Menu::At(ref m)) if m.rows.len() == 3));
    w.focus_plain();
    w.keys("down");
    assert_eq!(w.hi(), 1);
    w.keys("tab");
    assert!(w.menu().is_none());
    assert!(
        w.text()
            .ends_with(" @components/chat/SlashCommandPicker.tsx "),
        "{}",
        w.text()
    );
    assert!(w.seen().is_empty());
    assert!(w.box_focused());
    w.typed("@slash");
    w.focus_plain();
    w.keys("escape");
    assert!(w.menu().is_none());
    assert!(w.seen().is_empty());
}

#[test]
fn an_open_picker_takes_its_keys_from_another_text_field() {
    // Mirrored: the capture listener runs ahead of the focused field.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("/re");
    w.focus_field();
    w.cx.simulate_input("x");
    settle(w.cx);
    assert_eq!(w.field_text(), "x", "typing goes to the field");
    w.keys("down");
    assert_eq!(w.hi(), 1, "the picker took the arrow");
    w.keys("tab");
    assert_eq!(w.field_text(), "x");
    assert!(w.menu().is_none());
    assert!(w.text().starts_with('/') && w.text().ends_with(' '));
    assert!(w.box_focused());
}

#[test]
fn keys_go_where_they_did_without_an_open_picker() {
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("hello");
    w.focus_plain();
    w.seen();
    for k in ["down", "up", "enter", "escape", "cmd-up"] {
        w.keys(k);
    }
    assert_eq!(w.seen(), ["down", "up", "enter", "escape", "cmd-up"]);
    assert_eq!(w.text(), "hello", "the box never saw them");
    assert!(w.plain_focused());
}

#[test]
fn an_open_picker_passes_the_keys_it_has_no_rule_for() {
    // Cmd/Ctrl+↑/↓ (the history chord) and anything else.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("/re");
    w.focus_plain();
    w.seen();
    w.keys("cmd-down");
    w.keys("ctrl-up");
    w.keys("a");
    assert_eq!(w.seen(), ["cmd-down", "ctrl-up", "a"]);
    assert_eq!(w.hi(), 0);
    assert_eq!(w.text(), "/re");
}

#[test]
fn an_unmounted_composer_takes_no_keys() {
    // The picker's listener goes with it (off the chat page, say).
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("/re");
    let listens = |w: &mut Win<'_>| {
        let view = w.view.clone();
        w.cx.update(|window, cx| view.read(cx).picker_listens(window, cx))
    };
    assert!(listens(&mut w));
    w.set_mounted(false);
    assert!(!listens(&mut w), "no Tab to take ahead of the page's");
    w.focus_plain();
    w.seen();
    w.keys("down");
    w.keys("enter");
    assert_eq!(w.seen(), ["down", "enter"]);
    assert_eq!(w.text(), "/re");
    assert_eq!(w.hi(), 0);
}

#[test]
fn the_slash_picker_stops_escape_with_the_box_focused() {
    // SlashCommandPicker.tsx:213: `stopPropagation()`, no listener after
    // the capture phase: a window-level Escape (the permission card's)
    // never sees it.
    let mut app = app();
    let gate = Gate::new(true);
    let mut w = open(&mut app, gate);
    let observed = Rc::new(Cell::new(0));
    let seen = observed.clone();
    let _sub =
        w.cx.update(|_, cx| cx.observe_keystrokes(move |_, _, _| seen.set(seen.get() + 1)));
    w.bind(Some(S1));
    settle(w.cx);
    w.typed("/re");
    observed.set(0);
    w.keys("escape");
    assert!(w.menu().is_none());
    assert_eq!(observed.get(), 0, "stopped before dispatch");
    // A key no rule takes goes on to the editor's bindings.
    w.keys("left");
    assert_eq!(observed.get(), 1);
}
