//! Claudius GF754: the app writes a field's text while the user composes in it
//! with an input method. The field's own preedit ends with the write, but the
//! system still has it and would put it in again with the next key, so the app
//! tells the system to drop it, as Chromium does when a page sets the value.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::App;

type Hook = Rc<dyn Fn()>;

thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Sets what ends the system's composition. It is called with no update of the
/// app going on: the system may ask the field about its text.
pub fn set_end_composition(hook: Option<Hook>) {
    HOOK.with_borrow_mut(|h| *h = hook);
}

pub(super) fn end_composition(cx: &App) {
    let Some(hook) = HOOK.with_borrow(Clone::clone) else {
        return;
    };
    cx.spawn(async move |_| hook()).detach();
}
