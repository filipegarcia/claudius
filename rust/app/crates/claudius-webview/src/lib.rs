//! The native WebView (U06c, U18e, U21p11f3), on `gpui-webview` 0.10.0 and Longbridge's
//! Wry fork `lb-wry` 0.53.3, the pair U00's spike validated. The only crate that links
//! wry; the transcript and the app reach it through what this exports.
//!
//! - [`sandbox`]: the HTML preview pane's policy as data (its configuration, CSP,
//!   scheme-to-route mapping, navigation and window-open decisions).
//! - [`pane`]: [`HtmlPane`], the element that owns a pane's web view while it is in
//!   view, and hides it while it is clipped or covered (the overlap rule).
//! - [`browser`]: the in-app browser window (`electron/ipc/in-app-browser.ts`).
//! - [`mac`]: what the pane needs from WebKit and AppKit past wry on macOS.
//! - [`page_ui`]: what a page may ask of the app on macOS (capture, windows, dialogs,
//!   files), with [`dialogs`] as its decisions and [`sheets`] as what the user sees.
//! - [`voiceover`]: web pages in the window's accessibility tree on macOS.
//! - [`native`]: the wry implementations; [`install`] makes them the panes' factory.
//!   Nothing in the tests reaches them: a web view needs a real window on screen.

pub mod browser;
pub mod dialogs;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod native;
#[cfg(target_os = "macos")]
pub mod page_ui;
pub mod pane;
pub mod sandbox;
#[cfg(target_os = "macos")]
pub mod sheets;
#[cfg(target_os = "macos")]
pub mod voiceover;

use std::rc::Rc;

use gpui_kit::App;

pub use pane::{
    Edit, HtmlPane, KEY_CONTEXT, LinkHandler, NativePane, PaneFactory, PaneNotice, PaneSpec,
    Presence, PressHandler, PreviewServer, RemoteHandler, serve, set_factory,
};
pub use sandbox::Served;

/// Makes wry the factory of every [`HtmlPane`]'s web view. The app calls this at
/// launch (never `claudius_app::init`, which the tests call too).
pub fn install(cx: &mut App) {
    set_factory(Some(Rc::new(native::WryPanes)), cx);
}
