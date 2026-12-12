//! The text field behind a selector, for [`crate::Drive::fill`] (U21d1).
//!
//! A gpui-kit `Input` / `Textarea` / `Editor` draws one native editor
//! element, which gpui-base registers with its test support (the workspace's
//! test builds turn `test-support` on): its bounds, whether it holds the
//! focus, and its value where the field exposes one (a password doesn't).
//! It doesn't say whether the field is disabled or read-only: `fill` learns
//! that from what the field does (no focus on a click, a value that stays).
//! The driver finds the editor by where it is drawn, inside the selector's
//! element, so a `debug_selector` on the field's frame names the field.
//!
//! It only reads: what `fill` changes goes through the window's key
//! dispatch and the focused field's own input handler.

use gpui::{Bounds, ElementId, Pixels, VisualTestContext};
use gpui_kit::test::TestQueryExt as _;

/// The id gpui-base gives every input's editor element
/// (`input/base/state.rs`, `EDITOR_ELEMENT_ID`; private there). The fill
/// tests fail on a gpui-kit that renames it: no field is found.
const EDITOR_ID: &str = "input-state";

/// What the last frame says of a text field.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Field {
    pub bounds: Bounds<Pixels>,
    /// Whether the editor holds the keyboard focus.
    pub focused: bool,
    /// The field's value; `None` when it exposes none (a password).
    pub value: Option<String>,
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
                value: e.value().map(str::to_owned),
            })
            .collect()
    })
}
