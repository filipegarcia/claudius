//! U22g1: what an input reports of an IME composition. A browser fires
//! `input` for every edit of a preedit (`insertCompositionText`, with
//! `isComposing` set), and for its commit before `compositionend`; React's
//! `onChange` runs for each that changes the value. gpui-base's input
//! reports a composition once, at its commit, unless `report_preedit` asks
//! for every preedit edit (the chat composer does), and
//! `change_is_composing` tells a composition's `Change` from a typed one.
//!
//! The input method's calls go straight to the state's
//! `EntityInputHandler` methods: `replace_and_mark_text_in_range` is
//! `setMarkedText:`, `replace_text_in_range` `insertText:` and
//! `unmark_text` `unmarkText`. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, EntityInputHandler as _, IntoElement,
    ParentElement as _, Render, Subscription, TestAppContext, TestDispatcher, VisualTestContext,
    Window, WindowOptions, div,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{
    InputEditsEvent, InputEvent, InputState, Textarea, TextareaState,
};

/// One `Change`: the value then, and whether a composition made it.
type Seen = Rc<RefCell<Vec<(String, bool)>>>;

/// The text rebuilt from the `InputEditsEvent`s, and each edit's
/// `[start_byte, old_end_byte, new_end_byte]`.
type Mirror = Rc<RefCell<(String, Vec<[usize; 3]>)>>;

/// The window's root: draws `field` when it has one, so key bindings reach it.
#[derive(Default)]
struct Host {
    field: Option<Entity<TextareaState>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(self.field.as_ref().map(Textarea::new))
    }
}

fn window() -> (VisualTestContext, Entity<Host>) {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(gpui_kit::init);
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Host::default())
            })
        })
        .expect("window opens");
    (VisualTestContext::from_window(handle, &app), host)
}

/// Records every `Change` of `input`, and replays its edit batches onto
/// `mirror`'s text as an incremental consumer would.
fn watch<T>(
    cx: &mut VisualTestContext,
    input: &Entity<T>,
    seen: &Seen,
    mirror: &Mirror,
    read: fn(&T) -> (String, bool),
) -> [Subscription; 2]
where
    T: 'static + gpui::EventEmitter<InputEvent> + gpui::EventEmitter<InputEditsEvent>,
{
    let seen = seen.clone();
    let mirror = mirror.clone();
    cx.update(|_, cx| {
        [
            cx.subscribe(input, move |input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    seen.borrow_mut().push(read(input.read(cx)));
                }
            }),
            cx.subscribe(input, move |_, ev: &InputEditsEvent, _| {
                let (text, edits) = &mut *mirror.borrow_mut();
                for (edit, after) in ev.edits() {
                    let after = after.to_string();
                    let new = &after[edit.start_byte..edit.new_end_byte];
                    text.replace_range(edit.start_byte..edit.old_end_byte, new);
                    assert_eq!(*text, after, "each edit lands on its snapshot");
                    edits.push([edit.start_byte, edit.old_end_byte, edit.new_end_byte]);
                }
            }),
        ]
    })
}

fn textarea(cx: &mut VisualTestContext, report: bool) -> Entity<TextareaState> {
    cx.update(|window, cx| cx.new(|cx| TextareaState::new(window, cx).report_preedit(report)))
}

fn read_textarea(s: &TextareaState) -> (String, bool) {
    (s.value().to_string(), s.change_is_composing())
}

/// `setMarkedText:` with the caret at the preedit's end.
fn mark(cx: &mut VisualTestContext, input: &Entity<TextareaState>, preedit: &str) {
    let end = preedit.encode_utf16().count();
    cx.update(|window, cx| {
        input.update(cx, |s, cx| {
            s.replace_and_mark_text_in_range(None, preedit, Some(end..end), window, cx)
        })
    });
    cx.run_until_parked();
}

/// `insertText:`: a commit over the preedit, or a typed insertion.
fn insert(cx: &mut VisualTestContext, input: &Entity<TextareaState>, text: &str) {
    cx.update(|window, cx| {
        input.update(cx, |s, cx| s.replace_text_in_range(None, text, window, cx))
    });
    cx.run_until_parked();
}

fn unmark(cx: &mut VisualTestContext, input: &Entity<TextareaState>) {
    cx.update(|window, cx| input.update(cx, |s, cx| s.unmark_text(window, cx)));
    cx.run_until_parked();
}

fn take(seen: &Seen) -> Vec<(String, bool)> {
    std::mem::take(&mut *seen.borrow_mut())
}

fn owned(changes: &[(&str, bool)]) -> Vec<(String, bool)> {
    changes.iter().map(|(t, c)| (t.to_string(), *c)).collect()
}

#[test]
fn an_input_reports_a_composition_once_by_default() {
    let (mut cx, _) = window();
    let input = textarea(&mut cx, false);
    let seen = Seen::default();
    let mirror = Mirror::default();
    let _subs = watch(&mut cx, &input, &seen, &mirror, read_textarea);
    mark(&mut cx, &input, "n");
    mark(&mut cx, &input, "ni");
    assert_eq!(take(&seen), owned(&[]), "nothing while it is marked");
    insert(&mut cx, &input, "\u{4f60}");
    assert_eq!(take(&seen), owned(&[("\u{4f60}", true)]), "the commit");
    insert(&mut cx, &input, "x");
    assert_eq!(take(&seen), owned(&[("\u{4f60}x", false)]), "typed");
    // Unmarked with its text: the composition's change, at the unmark.
    mark(&mut cx, &input, "a");
    assert_eq!(take(&seen), owned(&[]));
    unmark(&mut cx, &input);
    assert_eq!(take(&seen), owned(&[("\u{4f60}xa", true)]));
    assert_eq!(mirror.borrow().0, "\u{4f60}xa");
}

#[test]
fn report_preedit_reports_every_preedit_edit() {
    let (mut cx, _) = window();
    let input = textarea(&mut cx, true);
    let seen = Seen::default();
    let mirror = Mirror::default();
    let _subs = watch(&mut cx, &input, &seen, &mirror, read_textarea);
    mark(&mut cx, &input, "n");
    mark(&mut cx, &input, "ni");
    assert_eq!(take(&seen), owned(&[("n", true), ("ni", true)]));
    // The same preedit with the input method's caret moved: no new text.
    cx.update(|window, cx| {
        input.update(cx, |s, cx| {
            s.replace_and_mark_text_in_range(None, "ni", Some(1..1), window, cx)
        })
    });
    cx.run_until_parked();
    assert_eq!(take(&seen), owned(&[]));
    // The commit is still the composition's (Chromium fires its `input`
    // before `compositionend`); the next keystroke is typed.
    insert(&mut cx, &input, "\u{4f60}");
    assert_eq!(take(&seen), owned(&[("\u{4f60}", true)]));
    insert(&mut cx, &input, "x");
    assert_eq!(take(&seen), owned(&[("\u{4f60}x", false)]));
    // Cancelled with an empty preedit: the text goes back, as composed.
    // Each edit is the preedit's own, after the 4 bytes before it.
    mirror.borrow_mut().1.clear();
    mark(&mut cx, &input, "a");
    mark(&mut cx, &input, "");
    assert_eq!(
        take(&seen),
        owned(&[("\u{4f60}xa", true), ("\u{4f60}x", true)])
    );
    assert_eq!(mirror.borrow().1, [[4, 4, 5], [4, 5, 4]]);
    // Unmarked: its text was reported already, so nothing more.
    mark(&mut cx, &input, "b");
    assert_eq!(take(&seen), owned(&[("\u{4f60}xb", true)]));
    unmark(&mut cx, &input);
    assert_eq!(take(&seen), owned(&[]));
    // And a keystroke after it is typed, its edit only its own.
    insert(&mut cx, &input, "c");
    assert_eq!(take(&seen), owned(&[("\u{4f60}xbc", false)]));
    assert_eq!(mirror.borrow().0, "\u{4f60}xbc");
    assert_eq!(
        cx.update(|_, cx| input.read(cx).value().to_string()),
        "\u{4f60}xbc"
    );
}

#[test]
fn a_single_line_input_flags_its_commit_too() {
    let (mut cx, _) = window();
    let input =
        cx.update(|window, cx| cx.new(|cx| InputState::new(window, cx).report_preedit(true)));
    let seen = Seen::default();
    let mirror = Mirror::default();
    let _subs = watch(&mut cx, &input, &seen, &mirror, |s: &InputState| {
        (s.value().to_string(), s.change_is_composing())
    });
    cx.update(|window, cx| {
        input.update(cx, |s, cx| {
            s.replace_and_mark_text_in_range(None, "\u{b4}", Some(1..1), window, cx);
            s.replace_text_in_range(None, "\u{e9}", window, cx);
            s.replace_text_in_range(None, "t", window, cx);
        })
    });
    cx.run_until_parked();
    // Queued `Change`s are read after the update, as the text is: the
    // events come in order, and each batch of edits keeps its own snapshot.
    assert_eq!(take(&seen).len(), 3);
    assert_eq!(mirror.borrow().0, "\u{e9}t");
    cx.update(|window, cx| {
        input.update(cx, |s, cx| {
            s.replace_and_mark_text_in_range(None, "\u{b4}", Some(1..1), window, cx)
        })
    });
    cx.run_until_parked();
    assert_eq!(take(&seen), owned(&[("\u{e9}t\u{b4}", true)]));
    cx.update(|window, cx| {
        input.update(cx, |s, cx| {
            s.replace_text_in_range(None, "\u{e9}", window, cx)
        })
    });
    cx.run_until_parked();
    assert_eq!(take(&seen), owned(&[("\u{e9}t\u{e9}", true)]));
    cx.update(|window, cx| {
        input.update(cx, |s, cx| s.replace_text_in_range(None, "!", window, cx))
    });
    cx.run_until_parked();
    assert_eq!(take(&seen), owned(&[("\u{e9}t\u{e9}!", false)]));
}

#[test]
fn a_typed_edit_after_a_composition_is_no_composing_change() {
    // A multi-cursor paste emits from the batch replacement no input method
    // reaches: the unmark's flag must not outlive the unmark's own `Change`.
    let (mut cx, host) = window();
    let input = textarea(&mut cx, false);
    cx.update(|_, cx| {
        host.update(cx, |h, cx| {
            h.field = Some(input.clone());
            cx.notify();
        })
    });
    cx.update(|window, cx| input.update(cx, |s, cx| s.focus(window, cx)));
    cx.run_until_parked();
    let seen = Seen::default();
    let mirror = Mirror::default();
    let _subs = watch(&mut cx, &input, &seen, &mirror, read_textarea);
    insert(&mut cx, &input, "ab\ncd");
    mark(&mut cx, &input, "e");
    unmark(&mut cx, &input);
    assert_eq!(take(&seen), owned(&[("ab\ncd", false), ("ab\ncde", true)]));
    cx.update(|_, cx| {
        input.update(cx, |s, cx| {
            s.set_selected_range(2..2, cx);
            s.add_selection(5..5, cx);
        });
        cx.write_to_clipboard(ClipboardItem::new_string("1\n2".into()));
    });
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    assert_eq!(take(&seen), owned(&[("ab1\ncd2e", false)]));
}
