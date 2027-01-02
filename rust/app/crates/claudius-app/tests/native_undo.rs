//! GF868: Undo and Redo of the menu go to GPUI only while its own view has
//! the keyboard, else to what AppKit's window does with them. The classes
//! here stand in for AppKit's: no window opens.

#![cfg(target_os = "macos")]

use std::cell::{Cell, RefCell};

use claudius_app::native_undo::{answer_in, set_gpui};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel};
use objc2::{ClassType as _, msg_send, sel};

thread_local! {
    static SEEN: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    static FIRST: Cell<*mut AnyObject> = const { Cell::new(std::ptr::null_mut()) };
}

fn note(what: &'static str) {
    SEEN.with_borrow_mut(|s| s.push(what));
}

fn seen() -> Vec<&'static str> {
    SEEN.take()
}

extern "C-unwind" fn window_undo(_: &AnyObject, _: Sel, _: *mut AnyObject) {
    note("window undo");
}
extern "C-unwind" fn window_redo(_: &AnyObject, _: Sel, _: *mut AnyObject) {
    note("window redo");
}
extern "C-unwind" fn window_validate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> Bool {
    note("window validate");
    Bool::NO
}
extern "C-unwind" fn first_responder(_: &AnyObject, _: Sel) -> *mut AnyObject {
    FIRST.get()
}
extern "C-unwind" fn gpui_undo(_: &AnyObject, _: Sel, _: *mut AnyObject) {
    note("gpui undo");
}
extern "C-unwind" fn gpui_redo(_: &AnyObject, _: Sel, _: *mut AnyObject) {
    note("gpui redo");
}
extern "C-unwind" fn gpui_validate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> Bool {
    note("gpui validate");
    Bool::YES
}
extern "C-unwind" fn undo_action(_: &AnyObject, _: Sel) -> Sel {
    sel!(undo:)
}
extern "C-unwind" fn close_action(_: &AnyObject, _: Sel) -> Sel {
    sel!(performClose:)
}

fn class(
    name: &std::ffi::CStr,
    up: &AnyClass,
    add: impl FnOnce(&mut ClassBuilder),
) -> &'static AnyClass {
    let mut builder = ClassBuilder::new(name, up).expect("a new class");
    add(&mut builder);
    builder.register()
}

fn new(class: &AnyClass) -> Retained<AnyObject> {
    // SAFETY: a plain `NSObject` subclass.
    unsafe { msg_send![class, new] }
}

#[test]
fn undo_and_redo_go_to_what_has_the_keyboard() {
    let object = NSObject::class();
    // SAFETY (all of them): each function has its selector's signature.
    let app_window = class(c"FakeNSWindow", object, |c| unsafe {
        c.add_method(sel!(undo:), window_undo as extern "C-unwind" fn(_, _, _));
        c.add_method(sel!(redo:), window_redo as extern "C-unwind" fn(_, _, _));
        c.add_method(
            sel!(validateMenuItem:),
            window_validate as extern "C-unwind" fn(_, _, _) -> _,
        );
        c.add_method(
            sel!(firstResponder),
            first_responder as extern "C-unwind" fn(_, _) -> _,
        );
    });
    let gpui_window = class(c"FakeGPUIWindow", app_window, |_| {});
    answer_in(gpui_window);
    // AppKit makes such a class of a window something observes.
    let observed = class(c"FakeObservedWindow", gpui_window, |_| {});
    let delegate = new(class(c"FakeDelegate", object, |c| unsafe {
        c.add_method(sel!(undo:), gpui_undo as extern "C-unwind" fn(_, _, _));
        c.add_method(sel!(redo:), gpui_redo as extern "C-unwind" fn(_, _, _));
        c.add_method(
            sel!(validateMenuItem:),
            gpui_validate as extern "C-unwind" fn(_, _, _) -> _,
        );
    }));
    // GPUI's own class, which its crate registers; only its class is asked.
    let view: *mut AnyObject = {
        let class = AnyClass::get(c"GPUIView").expect("GPUI's view class");
        // SAFETY: an instance that is never initialized, used or freed.
        unsafe { objc2::ffi::class_createInstance(class, 0) }
    };
    assert!(!view.is_null());
    let page = new(class(c"FakePage", object, |_| {}));
    let undo_item = new(class(c"FakeUndoItem", object, |c| unsafe {
        c.add_method(sel!(action), undo_action as extern "C-unwind" fn(_, _) -> _);
    }));
    let close_item = new(class(c"FakeCloseItem", object, |c| unsafe {
        c.add_method(
            sel!(action),
            close_action as extern "C-unwind" fn(_, _) -> _,
        );
    }));
    set_gpui(Retained::as_ptr(&delegate).cast_mut());

    for kind in [gpui_window, observed] {
        let window = new(kind);
        let ask = |item: &AnyObject| -> bool {
            // SAFETY: the method takes one object.
            unsafe { msg_send![&*window, validateMenuItem: item] }
        };
        let both = || unsafe {
            let none: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![&*window, undo: none];
            let _: () = msg_send![&*window, redo: none];
        };

        for first in [std::ptr::null_mut(), view] {
            FIRST.set(first);
            both();
            assert!(ask(&undo_item));
            assert_eq!(seen(), ["gpui undo", "gpui redo", "gpui validate"]);
        }
        FIRST.set(Retained::as_ptr(&page).cast_mut());
        both();
        assert!(!ask(&undo_item));
        assert_eq!(seen(), ["window undo", "window redo", "window validate"]);

        // Other items are the window's as before.
        FIRST.set(view);
        assert!(!ask(&close_item));
        assert_eq!(seen(), ["window validate"]);
    }
}
