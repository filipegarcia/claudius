//! The Dock's icon with a pop-out on screen (GF1123): the main window closed
//! before comes back. `main_window::dock` in front of a delegate made here; a
//! test of its own, since it holds for the whole process.
#![cfg(target_os = "macos")]

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use claudius_app::main_window::dock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ClassBuilder, NSObject, Sel};
use objc2::{ClassType as _, msg_send, sel};

static REOPENED: AtomicUsize = AtomicUsize::new(0);

/// GPUI's answer: its callback runs only when no window is visible.
extern "C-unwind" fn as_gpui(_: &AnyObject, _: Sel, _: *mut AnyObject, has_visible: Bool) -> Bool {
    if !has_visible.as_bool() {
        REOPENED.fetch_add(1, Relaxed);
    }
    Bool::YES
}

#[test]
fn the_dock_icon_brings_back_a_closed_main_window() {
    let mut class = ClassBuilder::new(c"DockIconDelegate", NSObject::class()).expect("a new class");
    // SAFETY: the selector's signature.
    unsafe {
        class.add_method(
            sel!(applicationShouldHandleReopen:hasVisibleWindows:),
            as_gpui as extern "C-unwind" fn(_, _, _, _) -> _,
        );
    }
    let class = class.register();
    dock::watch_class(class);
    dock::watch_class(class);
    // SAFETY: `NSObject`'s `new`.
    let delegate: Retained<AnyObject> = unsafe { msg_send![class, new] };
    let click = |has_visible: bool| {
        let app: *mut AnyObject = std::ptr::null_mut();
        // SAFETY: the selector's signature.
        let _: Bool = unsafe {
            msg_send![&*delegate, applicationShouldHandleReopen: app, hasVisibleWindows: Bool::new(has_visible)]
        };
        REOPENED.swap(0, Relaxed)
    };

    assert_eq!(click(true), 0, "the main window is open");
    assert_eq!(click(false), 1, "no window is");
    dock::set_main_closed(true);
    assert_eq!(click(true), 1, "only a pop-out is");
    dock::set_main_closed(false);
    assert_eq!(click(true), 0, "shown again");
}
