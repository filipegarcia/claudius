//! What a preview pane needs from WebKit and AppKit that wry doesn't reach (GF459),
//! checked in an offscreen WKWebView on macOS 27.0 (`examples/preview_guard.rs`):
//!
//! - [`compile_rules`] / [`add_rules`]: a content rule list, beside the page's
//!   `Content-Security-Policy`.
//! - [`webrtc_off`]: no `RTCPeerConnection` in the page.
//! - [`watch_clicks`]: the user's own clicks in the page. A navigation's type can't tell
//!   them from a script's `click()`, so they are read where they arrive, as the app's
//!   events.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Instant;

use block2::RcBlock;
use futures::channel::oneshot;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol as _};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventType, NSView};
use objc2_foundation::{NSError, NSPointInRect, NSString};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore};
use wry::WebViewExtMacOS as _;

use crate::sandbox::Gesture;

/// Compiles `rules` (WebKit's content blocker JSON); `None` when it couldn't. WebKit
/// keeps the compiled list under one name and hands it back until `rules` changes.
pub fn compile_rules(rules: &str) -> oneshot::Receiver<Option<Retained<WKContentRuleList>>> {
    let (tx, rx) = oneshot::channel();
    // SAFETY: on the main thread (`mtm`); the store is WebKit's own.
    let store = MainThreadMarker::new()
        .and_then(|mtm| unsafe { WKContentRuleListStore::defaultStore(mtm) });
    let Some(store) = store else {
        return rx;
    };
    let tx = RefCell::new(Some(tx));
    let done = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
        // SAFETY: WebKit passes a list or nil, and an error or nil, alive for the call.
        let list = unsafe { Retained::retain(list) };
        if let Some(e) = unsafe { error.as_ref() } {
            eprintln!("[webview] the preview's content rules: {e}");
        }
        if let Some(tx) = tx.borrow_mut().take() {
            let _ = tx.send(list);
        }
    });
    // SAFETY: every argument is set, and the block takes what WebKit passes it.
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&NSString::from_str("claudius-preview")),
            Some(&NSString::from_str(rules)),
            Some(&done),
        );
    }
    rx
}

/// Puts `rules` on the web view, for everything it loads from now on.
pub fn add_rules(webview: &wry::WebView, rules: &WKContentRuleList) {
    // SAFETY: the web view's own controller, on the main thread (`Retained` isn't Send).
    unsafe { webview.manager().addContentRuleList(rules) };
}

/// Turns WebRTC off for the pages the web view loads from now on; whether it could.
/// The switch is WebKit's own (`_setPeerConnectionEnabled:`), not in its public
/// headers, so it is asked for first.
pub fn webrtc_off(webview: &wry::WebView) -> bool {
    // SAFETY: the web view's own preferences, on the main thread; the setter takes one
    // BOOL and is called only when the object has it.
    unsafe {
        let preferences = webview.webview().configuration().preferences();
        if !preferences.respondsToSelector(sel!(_setPeerConnectionEnabled:)) {
            return false;
        }
        let _: () = msg_send![&*preferences, _setPeerConnectionEnabled: false];
    }
    true
}

/// Watches the app's events for the user's clicks in a page; dropped, it stops.
pub struct Clicks(Retained<AnyObject>);

impl Drop for Clicks {
    fn drop(&mut self) {
        // SAFETY: what `addLocalMonitor…` returned, removed once.
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

/// Return and the keypad's Enter (`kVK_Return`, `kVK_ANSI_KeypadEnter`), which follow
/// the link that has the keyboard.
const ENTER: [u16; 2] = [36, 76];

/// Tells `gesture` of each click in the shown page, and of each Return pressed in it.
pub fn watch_clicks(webview: &wry::WebView, gesture: Rc<RefCell<Gesture>>) -> Option<Clicks> {
    let page = webview.webview();
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit passes a live event, on the main thread.
        if in_page(unsafe { event.as_ref() }, &page) {
            gesture.borrow_mut().press(Instant::now());
        }
        event.as_ptr()
    });
    // SAFETY: the block returns the event it was given.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(
            NSEventMask::LeftMouseUp | NSEventMask::KeyDown,
            &handler,
        )
    };
    monitor.map(Clicks)
}

/// Whether `event` is a click on `page`, or Return pressed in it.
fn in_page(event: &NSEvent, page: &NSView) -> bool {
    let Some(window) = page.window() else {
        return false;
    };
    if page.isHiddenOrHasHiddenAncestor() || event.windowNumber() != window.windowNumber() {
        return false;
    }
    if event.r#type() == NSEventType::KeyDown {
        return ENTER.contains(&event.keyCode())
            && window
                .firstResponder()
                .and_then(|r| r.downcast::<NSView>().ok())
                .is_some_and(|v| v.isDescendantOf(page));
    }
    let at = page.convertPoint_fromView(event.locationInWindow(), None);
    NSPointInRect(at, page.bounds())
}
