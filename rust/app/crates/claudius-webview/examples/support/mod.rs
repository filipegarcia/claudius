//! What the guard examples share: an app that shows nothing, a window that is never
//! ordered in, and WebKit's made-up microphone and camera.

use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol as _;
use objc2::{MainThreadMarker, MainThreadOnly as _, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEventMask, NSView,
    NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize};
use wry::WebViewExtMacOS as _;
use wry::raw_window_handle as rwh;

/// A window handle for wry's `build_as_child`: a view of a window the example keeps.
pub struct Parent(Retained<NSView>);

impl rwh::HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
        let view = std::ptr::NonNull::from(&*self.0).cast();
        let raw = rwh::RawWindowHandle::AppKit(rwh::AppKitWindowHandle::new(view));
        // SAFETY: the view lives as long as `self`.
        Ok(unsafe { rwh::WindowHandle::borrow_raw(raw) })
    }
}

/// The app, which never activates or shows in the Dock.
pub fn app() -> Retained<NSApplication> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new().expect("the main thread"));
    app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    app
}

/// Runs the app's events until `done`, or for `time` at most; whether it was done.
pub fn pump_until(app: &NSApplication, time: Duration, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + time;
    while Instant::now() < end {
        if done() {
            return true;
        }
        // SAFETY: AppKit's own run loop mode, on the main thread.
        let event = app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::Any,
            Some(&NSDate::dateWithTimeIntervalSinceNow(0.02)),
            unsafe { NSDefaultRunLoopMode },
            true,
        );
        if let Some(event) = event {
            app.sendEvent(&event);
        }
    }
    done()
}

/// A window that is never ordered in, at `origin`, and its handle for wry.
pub fn hidden_window(app: &NSApplication, origin: NSPoint) -> (Retained<NSWindow>, Parent) {
    let frame = NSRect::new(origin, NSSize::new(400., 300.));
    // SAFETY: a plain window; the caller keeps it, and nothing closes it.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(app.mtm()),
            frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    let content = window.contentView().expect("a content view");
    (window, Parent(content))
}

/// Gives the pages of `webview` WebKit's mock microphone and camera instead of the Mac's
/// own, still asking the app first, and with no need for a focused window. Ends the
/// example when this WebKit can't: a page must never reach a real device here.
pub fn mock_capture(webview: &wry::WebView) {
    // SAFETY: WebKit's own switches (not in its public headers), each one BOOL, on the
    // main thread, and used only when the object has every one.
    let mocked = unsafe {
        let p = webview.webview().configuration().preferences();
        let has = [
            sel!(_setMockCaptureDevicesEnabled:),
            sel!(_mockCaptureDevicesEnabled),
            sel!(_setMockCaptureDevicesPromptEnabled:),
            sel!(_mockCaptureDevicesPromptEnabled),
            sel!(_setMediaDevicesEnabled:),
            sel!(_setGetUserMediaRequiresFocus:),
        ]
        .into_iter()
        .all(|s| p.respondsToSelector(s));
        has && {
            let _: () = msg_send![&*p, _setMockCaptureDevicesEnabled: true];
            let _: () = msg_send![&*p, _setMockCaptureDevicesPromptEnabled: true];
            let _: () = msg_send![&*p, _setMediaDevicesEnabled: true];
            let _: () = msg_send![&*p, _setGetUserMediaRequiresFocus: false];
            let on: bool = msg_send![&*p, _mockCaptureDevicesEnabled];
            let asks: bool = msg_send![&*p, _mockCaptureDevicesPromptEnabled];
            on && asks
        }
    };
    if !mocked {
        eprintln!("this WebKit has no mock capture devices: nothing was run");
        std::process::exit(2);
    }
}
