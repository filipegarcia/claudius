//! Claudius GF132: whether what is typed is a secret, for the app to tell the
//! system (macOS's secure keyboard entry). The focused masked input of the
//! active window holds it; it ends with the focus, the mask, the window's
//! activation or the input, whichever goes first.

use std::cell::{Cell, RefCell};

type Hook = Box<dyn Fn(bool)>;

thread_local! {
    static HELD: Cell<usize> = const { Cell::new(0) };
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Sets what is called with `true` when a secret starts to be typed and with
/// `false` when that ends, always in turns.
pub fn set_secure_entry(hook: Option<Hook>) {
    HOOK.with_borrow_mut(|h| *h = hook);
}

/// One input's hold.
pub(super) struct SecureEntry(());

impl SecureEntry {
    pub(super) fn hold() -> Self {
        step(1);
        Self(())
    }
}

impl Drop for SecureEntry {
    fn drop(&mut self) {
        step(-1);
    }
}

fn step(by: isize) {
    // `try_with`: an input can go with its thread.
    let told = HELD.try_with(|held| {
        let before = held.get();
        let now = before.saturating_add_signed(by);
        held.set(now);
        ((before == 0) != (now == 0)).then_some(now > 0)
    });
    if let Ok(Some(on)) = told {
        let _ = HOOK.try_with(|hook| {
            if let Some(hook) = hook.borrow().as_ref() {
                hook(on);
            }
        });
    }
}
