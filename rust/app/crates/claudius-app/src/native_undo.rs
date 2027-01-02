//! Edit → Undo and Redo on macOS go to what has the keyboard (GF868), as
//! Electron's roles do. GPUI's own menu items always act in the app's text
//! fields: not in a web page, and behind a save dialog in the draft.
//!
//! The two items send AppKit's `undo:` and `redo:` instead. A save dialog and
//! a web page answer them through their `NSWindow`; GPUI's windows hand them
//! to GPUI while its view has the keyboard ([`answer_in`]).

use std::ffi::CStr;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering::Relaxed};

use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::NSApplication;

type Act = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject);
type Validate = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> Bool;

/// GPUI's application delegate, which has the menu's handlers.
static GPUI: AtomicPtr<AnyObject> = AtomicPtr::new(null_mut());
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// Once, when the app runs. Not in `init`: tests have no AppKit.
pub fn install() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: the app's delegate lives as long as the app.
    set_gpui(unsafe { msg_send![&*app, delegate] });
    for class in [c"GPUIWindow", c"GPUIPanel"] {
        if let Some(class) = AnyClass::get(class) {
            answer_in(class);
        }
    }
    INSTALLED.store(true, Relaxed);
    menu_was_set();
}

/// GPUI's handlers (tests: another object).
#[doc(hidden)]
pub fn set_gpui(delegate: *mut AnyObject) {
    GPUI.store(delegate, Relaxed);
}

/// Adds the two actions and their validation to a window class of GPUI's.
#[doc(hidden)]
pub fn answer_in(class: &AnyClass) {
    let class = std::ptr::from_ref(class).cast_mut();
    // SAFETY: each function has its selector's signature; adding a method the
    // class inherits leaves the inherited one alone.
    unsafe {
        let act = std::mem::transmute::<Act, Imp>(act);
        let validate = std::mem::transmute::<Validate, Imp>(validate);
        class_addMethod(class, sel!(undo:), act, c"v@:@".as_ptr());
        class_addMethod(class, sel!(redo:), act, c"v@:@".as_ptr());
        class_addMethod(class, sel!(validateMenuItem:), validate, c"B@:@".as_ptr());
    }
}

/// GPUI made the menu anew: its Undo and Redo get AppKit's actions.
pub(crate) fn menu_was_set() {
    if !INSTALLED.load(Relaxed) {
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: AppKit's menu objects on the main thread, each used at once.
    unsafe {
        let menu: *mut AnyObject = msg_send![&*app, mainMenu];
        for top in items(menu) {
            let edit: *mut AnyObject = msg_send![top, submenu];
            if !reads(edit, c"Edit") {
                continue;
            }
            for item in items(edit) {
                if reads(item, c"Undo") {
                    let _: () = msg_send![item, setAction: sel!(undo:)];
                } else if reads(item, c"Redo") {
                    let _: () = msg_send![item, setAction: sel!(redo:)];
                }
            }
        }
    }
}

unsafe fn items(menu: *mut AnyObject) -> Vec<*mut AnyObject> {
    if menu.is_null() {
        return Vec::new();
    }
    // SAFETY: the caller's.
    unsafe {
        let count: isize = msg_send![menu, numberOfItems];
        (0..count)
            .map(|i| msg_send![menu, itemAtIndex: i])
            .collect()
    }
}

/// Whether a menu or an item has this title.
unsafe fn reads(titled: *mut AnyObject, title: &CStr) -> bool {
    if titled.is_null() {
        return false;
    }
    // SAFETY: the caller's; `UTF8String` is alive as long as the title.
    unsafe {
        let is: *mut AnyObject = msg_send![titled, title];
        let text: *const std::ffi::c_char = match is.is_null() {
            true => return false,
            false => msg_send![is, UTF8String],
        };
        !text.is_null() && CStr::from_ptr(text) == title
    }
}

/// Whether GPUI's own view has the window's keyboard (or nothing has).
unsafe fn gpui_has_keyboard(window: &AnyObject) -> bool {
    // SAFETY: an `NSWindow`; its first responder is alive for the call.
    unsafe {
        let first: *mut AnyObject = msg_send![window, firstResponder];
        if first.is_null() || std::ptr::eq(first, window) {
            return true;
        }
        AnyClass::get(c"GPUIView").is_some_and(|view| msg_send![first, isKindOfClass: view])
    }
}

/// The class above the one that has `ours` for `selector` (the window's own
/// class may be a subclass AppKit made).
fn above(window: &AnyObject, selector: Sel, ours: Imp) -> &'static AnyClass {
    let mut class = window.class();
    while let Some(up) = class.superclass()
        && let Some(method) = class.instance_method(selector)
        && std::ptr::fn_addr_eq(method.implementation(), ours)
    {
        class = up;
    }
    class
}

unsafe extern "C-unwind" fn act(this: &AnyObject, selector: Sel, sender: *mut AnyObject) {
    let gpui = GPUI.load(Relaxed);
    let undo = selector == sel!(undo:);
    // SAFETY: called by AppKit for its action, on the main thread; the class
    // above is `NSWindow` or `NSPanel`, which have both.
    unsafe {
        if !gpui.is_null() && gpui_has_keyboard(this) {
            return match undo {
                true => msg_send![gpui, undo: sender],
                false => msg_send![gpui, redo: sender],
            };
        }
        let up = above(this, selector, std::mem::transmute::<Act, Imp>(act));
        match undo {
            true => msg_send![super(this, up), undo: sender],
            false => msg_send![super(this, up), redo: sender],
        }
    }
}

unsafe extern "C-unwind" fn validate(
    this: &AnyObject,
    selector: Sel,
    item: *mut AnyObject,
) -> Bool {
    let gpui = GPUI.load(Relaxed);
    // SAFETY: as in [`act`]; AppKit passes the item it asks about.
    unsafe {
        let action: Option<Sel> = match item.is_null() {
            true => None,
            false => msg_send![item, action],
        };
        let ours = action.is_some_and(|a| a == sel!(undo:) || a == sel!(redo:));
        if ours && !gpui.is_null() && gpui_has_keyboard(this) {
            return msg_send![gpui, validateMenuItem: item];
        }
        let up = above(
            this,
            selector,
            std::mem::transmute::<Validate, Imp>(validate),
        );
        msg_send![super(this, up), validateMenuItem: item]
    }
}
