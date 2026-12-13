//! Tab leaves a multi-line text field (U22i1).
//!
//! In a browser Tab and Shift-Tab leave a `<textarea>`. gpui-base's
//! multi-line editor binds them to indent and outdent instead
//! (`input/base/state.rs`: `tab` → `IndentInline`, `shift-tab` →
//! `OutdentInline`, in the editor's own key context), and that binding
//! wins over the window root's Tab, so the keyboard never leaves the field,
//! forwards or backwards, and every tab stop after it cannot be reached.
//!
//! [`tab_leaves`] wraps the field's frame (any element around the
//! `Textarea`): the frame takes both actions in the capture phase, before
//! the editor sees them, and moves the focus as the window root's Tab does.
//! Tab then never indents in that field, as in the React page's plain
//! `<textarea>`; a field that is a code editor in the TS should not be
//! wrapped.
//!
//! Inside a modal (gpui-base's focus trap, as `claudius_overlays::Overlay`
//! with a backdrop) the focus stays in the modal: the walk goes on until it
//! is back inside the trap, as gpui-base's own Tab does (`root.rs`,
//! `advance_focus`). A bare `Window::focus_next` would step out of the
//! dialog into the page under it.

use gpui_kit::component::input::{IndentInline, OutdentInline};
use gpui_kit::{App, InteractiveElement, Window};

/// Tab and Shift-Tab leave the multi-line field drawn inside `frame`
/// instead of indenting it: see the [module docs](self).
///
/// ```ignore
/// tab_leaves(input_frame("prompt", c)).child(Textarea::new(&state))
/// ```
pub fn tab_leaves<E: InteractiveElement>(frame: E) -> E {
    frame
        .capture_action(|_: &IndentInline, window, cx| {
            leave(window, cx, Window::focus_next);
            cx.stop_propagation();
        })
        .capture_action(|_: &OutdentInline, window, cx| {
            leave(window, cx, Window::focus_prev);
            cx.stop_propagation();
        })
}

/// One step of the tab order; inside an active focus trap, on to the next
/// stop that is in the trap (at most one lap, then the trap's own handle).
fn leave(window: &mut Window, cx: &mut App, step: fn(&mut Window, &mut App)) {
    // The trap the field is in, read before the focus moves out of it.
    let trap = gpui_kit::base::active_focus_trap(window, cx);
    step(window, cx);
    let Some(trap) = trap else {
        return;
    };
    let mut seen = Vec::new();
    while !trap.contains_focused(window, cx) {
        let focused = window.focused(cx);
        if seen.contains(&focused) {
            trap.focus(window, cx);
            break;
        }
        seen.push(focused);
        step(window, cx);
    }
}
