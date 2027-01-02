//! Web pages in the window's accessibility tree on macOS (GF928).
//!
//! gpui's AccessKit adapter gives the window's content view a class of its own, whose
//! `accessibilityChildren` and `accessibilityHitTest:` answer with the app's own elements
//! only, so a web view in the window is in no list VoiceOver reads. [`include_pages`]
//! puts a method in front of each of the two: it asks AccessKit's, then adds the web
//! views that are shown. WebKit answers for what is inside a page.
//!
//! `examples/preview_guard.rs` checks it in a real window that is never shown.

use std::ffi::CStr;
use std::sync::Mutex;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Method, Sel};
use objc2::{msg_send, sel};
use objc2_app_kit::NSView;
use objc2_foundation::{NSArray, NSPoint, NSPointInRect};
use objc2_web_kit::WKWebView;
use wry::WebViewExtMacOS as _;

/// How accesskit_macos names the class it gives a view.
const ACCESSKIT: &[u8] = b"AccessKitSubclassOf";

type Children = unsafe extern "C-unwind" fn(&NSView, Sel) -> *mut NSArray;
type HitTest = unsafe extern "C-unwind" fn(&NSView, Sel, NSPoint) -> *mut AnyObject;

/// AccessKit's own methods, by the class they were taken from: each class once, however
/// many windows share it.
static REPLACED: Mutex<Vec<(&'static AnyClass, Children, HitTest)>> = Mutex::new(Vec::new());

/// Lets VoiceOver find `webview`, and every other shown web view of its window. Without
/// AccessKit on the window it does nothing: AppKit then lists the views itself.
pub fn include_pages(webview: &wry::WebView) {
    let Some(content) = webview.webview().window().and_then(|w| w.contentView()) else {
        return;
    };
    let Some(class) = accesskit_class(&content) else {
        return;
    };
    let mut replaced = REPLACED.lock().unwrap_or_else(|e| e.into_inner());
    if replaced.iter().any(|(c, ..)| *c == class) {
        return;
    }
    // The class's own methods, never one it inherits: that would change every view.
    let methods = class.instance_methods();
    let own = |name: Sel, types: &CStr| -> Option<&Method> {
        let method = methods.iter().find(|m| m.name() == name)?;
        // SAFETY: the method is alive, and its types are a C string.
        let encoding = unsafe { CStr::from_ptr(objc2::ffi::method_getTypeEncoding(*method)) };
        (encoding == types).then_some(*method)
    };
    let (Some(list), Some(hit)) = (
        own(sel!(accessibilityChildren), c"@@:"),
        own(sel!(accessibilityHitTest:), c"@@:{CGPoint=dd}"),
    ) else {
        eprintln!("[webview] AccessKit's methods changed: no web page for VoiceOver");
        return;
    };
    // SAFETY: the two methods take and return what `Children` and `HitTest` say (checked
    // above), the new ones have the same types, and AppKit calls them on this thread.
    unsafe {
        let list_imp = std::mem::transmute::<Imp, Children>(list.implementation());
        let hit_imp = std::mem::transmute::<Imp, HitTest>(hit.implementation());
        // Before the switch, as the new methods look theirs up here.
        replaced.push((class, list_imp, hit_imp));
        drop(replaced);
        list.set_implementation(std::mem::transmute::<Children, Imp>(children));
        hit.set_implementation(std::mem::transmute::<HitTest, Imp>(hit_test));
    }
}

/// The class AccessKit gave `view`, which may have one of AppKit's own over it.
fn accesskit_class(view: &NSView) -> Option<&'static AnyClass> {
    let object: &AnyObject = view;
    std::iter::successors(Some(object.class()), |c| c.superclass())
        .find(|c| c.name().to_bytes().starts_with(ACCESSKIT))
}

/// AccessKit's own methods for `view`.
fn replaced(view: &NSView) -> Option<(Children, HitTest)> {
    let class = accesskit_class(view)?;
    let replaced = REPLACED.lock().unwrap_or_else(|e| e.into_inner());
    let found = replaced.iter().find(|(c, ..)| *c == class)?;
    Some((found.1, found.2))
}

/// The web views shown under `view`, the lowest first.
fn pages(view: &NSView, out: &mut Vec<Retained<NSView>>) {
    for child in view.subviews() {
        if child.isHidden() {
            continue;
        }
        if child.downcast_ref::<WKWebView>().is_some() {
            out.push(child);
        } else {
            pages(&child, out);
        }
    }
}

/// `accessibilityChildren`: AccessKit's, then the shown web views.
unsafe extern "C-unwind" fn children(this: &NSView, cmd: Sel) -> *mut NSArray {
    let Some((original, _)) = replaced(this) else {
        return std::ptr::null_mut();
    };
    // SAFETY: AccessKit's own method, with the arguments AppKit gave this one; it returns
    // an autoreleased array or nil.
    let own = unsafe { original(this, cmd) };
    let mut shown = Vec::new();
    pages(this, &mut shown);
    if shown.is_empty() {
        return own;
    }
    let mut all: Vec<Retained<AnyObject>> = Vec::new();
    // SAFETY: as above.
    if let Some(own) = unsafe { own.as_ref() } {
        all.extend(own);
    }
    all.extend(shown.into_iter().map(Into::into));
    Retained::autorelease_return(NSArray::from_retained_slice(&all))
}

/// `accessibilityHitTest:`, `point` on the screen: what the page under it answers, else
/// AccessKit's. Native views are drawn over the app's own elements.
unsafe extern "C-unwind" fn hit_test(this: &NSView, cmd: Sel, point: NSPoint) -> *mut AnyObject {
    let mut shown = Vec::new();
    pages(this, &mut shown);
    if let Some(window) = this.window() {
        let at = window.convertPointFromScreen(point);
        for page in shown.iter().rev() {
            let at = page.convertPoint_fromView(at, None);
            // `visibleRect` is what the views above leave, and can be wider than the page.
            if NSPointInRect(at, page.bounds()) && NSPointInRect(at, page.visibleRect()) {
                // SAFETY: `NSAccessibility`'s method, which every view has.
                let inside: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&**page, accessibilityHitTest: point] };
                let inside = inside.unwrap_or_else(|| page.clone().into());
                return Retained::autorelease_return(inside);
            }
        }
    }
    match replaced(this) {
        // SAFETY: AccessKit's own method, with the arguments AppKit gave this one.
        Some((_, original)) => unsafe { original(this, cmd, point) },
        None => std::ptr::null_mut(),
    }
}
