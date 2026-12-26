//! The text field behind a selector, for [`crate::Drive::fill`] (U21d1, U21d1c).
//!
//! A gpui-kit `Input` / `Textarea` / `Editor` draws one native editor
//! element, which gpui-base registers with its test support (the workspace's
//! test builds turn `test-support` on): its bounds, whether it holds the
//! focus, whether it is disabled (the editor's AccessKit node carries the
//! flag, U21d1b), and its value where the field exposes one (a password
//! doesn't). It doesn't say whether the field is read-only or covered:
//! `fill` learns that from what the field does (a value that stays, no
//! focus on a click).
//! The driver finds the editor by where it is drawn, inside the selector's
//! element, so a `debug_selector` on the field's frame names the field.
//!
//! `OtpInput` (U21d1c) is not drawn as a native editor and does not register
//! with `test-support`: it renders individual digit cells that focus its
//! `OtpState` on click and accepts `backspace` and digit `KeyDownEvent`s.
//! When the window mounts `gpui_kit::base::Root`, `WindowExt::focused_input`
//! exposes `AnyInputState::Otp(Entity<OtpState>)`, giving exact length,
//! value, and masked state; without `Root`, `fill` probes focus and clears
//! via `backspace` keystrokes before typing each digit.
//!
//! Everything `fill` changes goes through the window's pointer/key dispatch
//! and the focused field's own handlers — never mutating state behind the
//! view.

use gpui::{
    Bounds, ElementId, Entity, FocusHandle, Keystroke, Modifiers, Pixels, VisualTestContext, point,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{AnyInputState, OtpState};
use gpui_kit::test::TestQueryExt as _;

use crate::Drive as _;
use crate::a11y::{self, Name};

/// The id gpui-base gives every input's editor element
/// (`input/base/state.rs`, `EDITOR_ELEMENT_ID`; private there). The fill
/// tests fail on a gpui-kit that renames it: no field is found.
const EDITOR_ID: &str = "input-state";

/// Backspace count used to clear an `OtpInput` when `Root` is not mounted
/// and its current length cannot be observed.
const OTP_CLEAR_STEPS: usize = 16;

/// What the last frame says of a text field.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Field {
    pub bounds: Bounds<Pixels>,
    /// Whether the editor holds the keyboard focus.
    pub focused: bool,
    /// Whether the field is disabled (its editor's node says so).
    pub disabled: bool,
    /// The field's value; `None` when it exposes none (a password).
    pub value: Option<String>,
}

/// Result of resolving an accessible label to a fillable/readable target.
pub(crate) enum LabelField {
    /// A gpui-kit `Input` / `Textarea` / `Editor` whose accessible label matched.
    Editor(Field),
    /// A labeled container (e.g. around an `OtpInput`) whose bounds may hold
    /// a non-editor field.
    Container {
        bounds: Bounds<Pixels>,
        all_labels: Vec<String>,
    },
}

/// The text fields drawn inside `within` (their centres are), top to bottom.
pub(crate) fn fields_in(cx: &mut VisualTestContext, within: Bounds<Pixels>) -> Vec<Field> {
    let editor = ElementId::Name(EDITOR_ID.into());
    cx.update(|window, _| {
        window
            .elements()
            .into_iter()
            .filter(|e| e.path().last() == Some(&editor))
            .filter(|e| within.contains(&e.bounds().center()))
            .map(|e| Field {
                bounds: e.bounds(),
                focused: e.focused() == Some(true),
                disabled: e.disabled() == Some(true),
                value: e.value().map(str::to_owned),
            })
            .collect()
    })
}

/// The one text field whose accessible label matches `name`. Panics when none
/// or more than one matches, listing all drawn text fields.
pub(crate) fn field_by_label(cx: &mut VisualTestContext, name: Name<'_>, why: &str) -> Field {
    match lookup_label(cx, name, why) {
        LabelField::Editor(field) => field,
        LabelField::Container { all_labels, .. } => panic!(
            "text field labeled {name} {why}: no matching text field is drawn. \
             Drawn text fields ({}): {}",
            all_labels.len(),
            all_labels.join(", ")
        ),
    }
}

/// Resolves an accessible label to either a native editor field or a uniquely
/// labeled container that may wrap an `OtpInput`.
pub(crate) fn lookup_label(cx: &mut VisualTestContext, name: Name<'_>, why: &str) -> LabelField {
    let editor = ElementId::Name(EDITOR_ID.into());
    let (mut hits, all_labels): (Vec<(String, Field)>, Vec<String>) = cx.update(|window, _| {
        let mut hits = Vec::new();
        let mut all_labels = Vec::new();
        for e in window
            .elements()
            .into_iter()
            .filter(|e| e.path().last() == Some(&editor))
        {
            match e.label() {
                Some(l) => {
                    all_labels.push(format!("{l:?}"));
                    if name.matches(l) {
                        hits.push((
                            l.to_owned(),
                            Field {
                                bounds: e.bounds(),
                                focused: e.focused() == Some(true),
                                disabled: e.disabled() == Some(true),
                                value: e.value().map(str::to_owned),
                            },
                        ));
                    }
                }
                None => all_labels.push("<unnamed>".into()),
            }
        }
        (hits, all_labels)
    });
    match hits.len() {
        1 => LabelField::Editor(hits.remove(0).1),
        0 => {
            let mut containers = a11y::find_label(cx, name);
            if containers.len() == 1 {
                LabelField::Container {
                    bounds: containers.remove(0).bounds,
                    all_labels,
                }
            } else {
                panic!(
                    "text field labeled {name} {why}: no matching text field is drawn. \
                     Drawn text fields ({}): {}",
                    all_labels.len(),
                    all_labels.join(", ")
                )
            }
        }
        n => panic!(
            "text field labeled {name} {why}: {n} matching text fields are drawn ({})",
            hits.into_iter()
                .map(|(l, _)| format!("{l:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Attempts to fill a gpui-kit `OtpInput` drawn inside `within`.
///
/// Returns `true` when an `OtpInput` was found and filled, `false` when no
/// focusable `OtpInput` is reachable inside `within` (restoring prior focus),
/// and panics with a clear diagnostic when the `OtpInput` is disabled or
/// rejects `text` (non-digit or longer than its length).
pub(crate) fn try_fill_otp(
    cx: &mut VisualTestContext,
    within: Bounds<Pixels>,
    desc: &str,
    text: &str,
) -> bool {
    let prev_focus = cx.update(|window, cx| window.focused(cx));
    if !focus_within(cx, within) {
        restore_focus(cx, prev_focus);
        return false;
    }

    if let Some(otp) = focused_otp(cx) {
        let (before, capacity) = cx.read(|cx| {
            let s = otp.read(cx);
            (s.value().to_string(), s.len())
        });
        if text.is_empty() && before.is_empty() {
            return true;
        }
        let expected = match normalize_otp_digits(text) {
            Ok(s) => s,
            Err(bad) => {
                restore_focus(cx, prev_focus);
                panic!(
                    "{desc} can't be filled: the OTP input only accepts digits \
                     (got {bad:?} in {text:?})"
                );
            }
        };
        if expected.len() > capacity {
            restore_focus(cx, prev_focus);
            panic!(
                "{desc} can't be filled: {text:?} has {} digits, \
                 but the OTP input only holds {capacity}",
                expected.len()
            );
        }
        for _ in 0..before.chars().count() {
            let taken =
                cx.update(|window, cx| window.dispatch_keystroke(backspace_keystroke(), cx));
            if !taken {
                restore_focus(cx, prev_focus);
                panic!(
                    "{desc} can't be filled: the OTP input didn't accept keyboard input \
                     (is it disabled?)"
                );
            }
        }
        for ch in text.chars() {
            let taken = cx.update(|window, cx| window.dispatch_keystroke(char_keystroke(ch), cx));
            if !taken {
                restore_focus(cx, prev_focus);
                panic!(
                    "{desc} can't be filled: the OTP input didn't accept keyboard input \
                     (is it disabled?)"
                );
            }
        }
        cx.settle();
        let after = cx.read(|cx| otp.read(cx).value().to_string());
        assert_eq!(
            after, expected,
            "{desc} can't be filled: OTP input value is {after:?} after filling {text:?}"
        );
        return true;
    }

    // With `Root` mounted, `OtpInput::render` always registers its state with
    // `WindowExt::focused_input`; reaching here means the focused element is
    // not an `OtpInput`.
    if has_kit_root(cx) {
        restore_focus(cx, prev_focus);
        return false;
    }

    // Without `Root`, probe via `backspace`: an enabled `OtpInput` always
    // handles `backspace` (even when empty), while a disabled `OtpInput` or a
    // non-field focusable element does not.
    let first_taken = cx.update(|window, cx| window.dispatch_keystroke(backspace_keystroke(), cx));
    if !first_taken {
        restore_focus(cx, prev_focus);
        panic!(
            "{desc} can't be filled: the focused element didn't accept keyboard input \
             (is it disabled, or not a text field?)"
        );
    }

    if let Err(bad) = normalize_otp_digits(text) {
        restore_focus(cx, prev_focus);
        panic!(
            "{desc} can't be filled: the OTP input only accepts digits (got {bad:?} in {text:?})"
        );
    }

    let clear_steps = OTP_CLEAR_STEPS.max(text.chars().count());
    for _ in 1..clear_steps {
        cx.update(|window, cx| window.dispatch_keystroke(backspace_keystroke(), cx));
    }
    for (i, ch) in text.chars().enumerate() {
        let taken = cx.update(|window, cx| window.dispatch_keystroke(char_keystroke(ch), cx));
        if !taken {
            restore_focus(cx, prev_focus);
            panic!(
                "{desc} can't be filled: the OTP input rejected {ch:?} at position {i} \
                 (is {text:?} longer than the OTP input's length?)"
            );
        }
    }
    cx.settle();
    true
}

/// Attempts to read the value of a gpui-kit `OtpInput` drawn inside `within`
/// (requires `gpui_kit::base::Root` so `WindowExt::focused_input` is available).
///
/// Returns `Some(Some(value))` for an unmasked `OtpInput`, `Some(None)` for a
/// masked `OtpInput`, or `None` when no `OtpInput` is observed in `within`.
/// Restores prior focus.
pub(crate) fn try_read_otp(
    cx: &mut VisualTestContext,
    within: Bounds<Pixels>,
) -> Option<Option<String>> {
    if !has_kit_root(cx) {
        return None;
    }
    let prev_focus = cx.update(|window, cx| window.focused(cx));
    if !focus_within(cx, within) {
        restore_focus(cx, prev_focus);
        return None;
    }
    let result = focused_otp(cx).map(|otp| {
        cx.read(|cx| {
            let s = otp.read(cx);
            (!s.is_masked()).then(|| s.value().to_string())
        })
    });
    restore_focus(cx, prev_focus);
    result
}

fn has_kit_root(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| window.root::<gpui_kit::base::Root>().flatten().is_some())
}

fn focused_otp(cx: &mut VisualTestContext) -> Option<Entity<OtpState>> {
    cx.update(|window, cx| {
        window.root::<gpui_kit::base::Root>().flatten()?;
        match window.focused_input(cx) {
            Some(AnyInputState::Otp(state)) => Some(state),
            _ => None,
        }
    })
}

/// Blurs current focus and clicks probe points inside `within` until an
/// element inside `within` takes focus.
///
/// `OtpInput` defaults to 2 groups with a `gap_5` (20px) gap right at
/// `within.center()`, so probing fractions across the width (and vertical
/// bands if needed) hits a cell regardless of group count or alignment.
fn focus_within(cx: &mut VisualTestContext, within: Bounds<Pixels>) -> bool {
    cx.update(|window, cx| window.blur(cx));
    const X_FRACS: [f32; 9] = [0.5, 0.25, 0.75, 0.15, 0.35, 0.65, 0.85, 0.08, 0.92];
    const Y_FRACS: [f32; 3] = [0.5, 0.75, 0.25];
    for yf in Y_FRACS {
        let y = within.origin.y + within.size.height * yf;
        for xf in X_FRACS {
            let x = within.origin.x + within.size.width * xf;
            cx.simulate_click(point(x, y), Modifiers::none());
            if cx.update(|window, cx| window.focused(cx).is_some()) {
                cx.settle();
                return true;
            }
        }
    }
    false
}

fn restore_focus(cx: &mut VisualTestContext, prev: Option<FocusHandle>) {
    cx.update(|window, cx| match prev {
        Some(handle) => window.focus(&handle, cx),
        None => window.blur(cx),
    });
    cx.settle();
}

fn backspace_keystroke() -> Keystroke {
    Keystroke {
        modifiers: Modifiers::none(),
        key: "backspace".into(),
        key_char: None,
    }
}

fn char_keystroke(ch: char) -> Keystroke {
    let s = ch.to_string();
    Keystroke {
        modifiers: Modifiers::none(),
        key: s.clone(),
        key_char: Some(s),
    }
}

/// Matches `gpui_base::OtpState::to_digit_char`: ASCII digits `'0'..='9'` and
/// fullwidth digits `'０'..='９'`.
fn otp_digit(ch: char) -> Option<char> {
    ch.to_digit(10).map(|_| ch).or_else(|| {
        let digit = (ch as u32).checked_sub('０' as u32)?;
        char::from_digit(digit, 10)
    })
}

fn normalize_otp_digits(text: &str) -> Result<String, char> {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match otp_digit(ch) {
            Some(d) => out.push(d),
            None => return Err(ch),
        }
    }
    Ok(out)
}
