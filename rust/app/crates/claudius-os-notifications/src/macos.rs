//! The macOS [`Desktop`]: toasts through `UNUserNotificationCenter`, the
//! badge on `NSApp.dockTile`. Deliberately thin and untested (a test must
//! never post a real toast or touch the real dock): every decision is
//! [`crate::deliver`]'s.
//!
//! - A binary outside an app bundle (`cargo run`) posts nothing:
//!   `UNUserNotificationCenter` aborts the process there
//!   ("bundleProxyForCurrentProcess is nil"). gpui guards its own center the
//!   same way.
//! - Each post asks for authorization first (alert, sound, badge; macOS
//!   prompts once, then answers at once) and adds the request when granted,
//!   so the first toast isn't lost to the prompt. A refusal or a failed add
//!   is logged, as Electron's `failed` event (`UNErrorDomain` 1 is an app
//!   whose signing identity isn't allowed to notify: a dev build).
//! - Clicks come back through gpui's delegate on the same center
//!   (`App::on_system_notification_response`, which hands any toast's
//!   identifier back as its tag): the shell registers it.

use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{MainThreadMarker, class, msg_send};
use objc2_foundation::{NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
    UNUserNotificationCenter,
};

use crate::deliver::{Desktop, Toast};

/// The macOS platform.
#[derive(Default)]
pub struct MacDesktop {
    /// The "not in a bundle" note was logged.
    noted: AtomicBool,
}

impl MacDesktop {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the process runs from an app bundle (the guard
    /// `UNUserNotificationCenter` needs).
    fn bundled(&self) -> bool {
        let bundled = NSBundle::mainBundle().bundleIdentifier().is_some();
        if !bundled && !self.noted.swap(true, Ordering::Relaxed) {
            eprintln!(
                "[os-notifications] not running from an app bundle: OS notifications are off"
            );
        }
        bundled
    }
}

fn log_error(what: &str, error: *mut NSError) {
    // SAFETY: when non-null, `error` is a valid `NSError` for the duration
    // of the callback.
    if let Some(error) = unsafe { error.as_ref() } {
        eprintln!(
            "[os-notifications] {what}: {} \u{2014} on macOS, 'UNErrorDomain error 1' means the app's signing identity is not authorised for notifications (System Settings \u{2192} Notifications).",
            error.localizedDescription()
        );
    }
}

impl Desktop for MacDesktop {
    fn post(&self, toast: &Toast) {
        if !self.bundled() {
            return;
        }
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&toast.title));
        content.setBody(&NSString::from_str(&toast.body));
        if !toast.silent {
            // `UNNotificationSound` is a feature gpui doesn't turn on; by
            // name, so enabling it doesn't rebuild gpui.
            // SAFETY: `+[UNNotificationSound defaultSound]` returns a
            // sound, and `-setSound:` takes one (or nil).
            unsafe {
                let sound: Option<Retained<AnyObject>> =
                    msg_send![class!(UNNotificationSound), defaultSound];
                let _: () = msg_send![&content, setSound: sound.as_deref()];
            }
        }
        // A nil trigger delivers at once.
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&toast.tag),
            &content,
            None,
        );
        let authorized = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            if !granted.as_bool() {
                log_error("authorization failed", error);
                if error.is_null() {
                    eprintln!("[os-notifications] notifications are not allowed for this app");
                }
                return;
            }
            let added = RcBlock::new(|error: *mut NSError| {
                log_error("OS notification FAILED", error);
            });
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(&request, Some(&added));
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert
                    | UNAuthorizationOptions::Sound
                    | UNAuthorizationOptions::Badge,
                &authorized,
            );
    }

    fn set_badge(&self, label: &str) {
        // AppKit is main-thread only (the shell calls this from its
        // observers, on the main thread).
        if MainThreadMarker::new().is_none() {
            return;
        }
        // SAFETY: on the main thread; `sharedApplication` and `dockTile`
        // return objects, `setBadgeLabel:` takes a string (empty hides it).
        unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let tile: Option<Retained<AnyObject>> = msg_send![&app, dockTile];
            if let Some(tile) = tile {
                let label = NSString::from_str(label);
                let _: () = msg_send![&tile, setBadgeLabel: &*label];
            }
        }
    }
}
