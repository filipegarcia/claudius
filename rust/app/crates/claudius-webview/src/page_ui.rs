//! What a page asks of the app on macOS (GF855): Claudius's own `WKUIDelegate`, in place
//! of the one wry puts on a web view while it builds it (and never again).
//!
//! - the microphone and the camera: refused, for every page;
//! - a new window (`window.open`, `target=_blank`): never made here; its address goes to
//!   the in-app browser's routing, and nowhere from a preview;
//! - a file chooser: the system's open panel.
//!
//! WebKit reads which methods a delegate has when it is set, and answers for the ones it
//! lacks; so every method wry's has is here.

use std::ptr::null_mut;

use block2::DynBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
use objc2_foundation::{NSArray, NSURL};
use objc2_web_kit::{
    WKFrameInfo, WKMediaCaptureType, WKNavigationAction, WKOpenPanelParameters,
    WKPermissionDecision, WKSecurityOrigin, WKUIDelegate, WKWebView, WKWebViewConfiguration,
    WKWindowFeatures,
};
use wry::WebViewExtMacOS as _;

/// Told the address a page asks to open in a new window.
pub type NewWindowHandler = Box<dyn Fn(String)>;

struct Ivars {
    on_new_window: Option<NewWindowHandler>,
}

define_class!(
    // SAFETY: NSObject has no subclassing rules, and this type has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "ClaudiusPageUIDelegate"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct PageUi;

    unsafe impl NSObjectProtocol for PageUi {}

    // SAFETY: each method has the protocol's signature.
    unsafe impl WKUIDelegate for PageUi {
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn media_capture(
            &self,
            _webview: &WKWebView,
            _origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            _type: WKMediaCaptureType,
            decide: &DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            decide.call((WKPermissionDecision::Deny,));
        }

        /// Reads the address alone: the web view's window may have no screen, or be gone.
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn new_window(
            &self,
            _webview: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            // SAFETY: plain getters of a live action, on the main thread.
            let url = unsafe { action.request() }.URL();
            if let Some(url) = url.and_then(|url| url.absoluteString())
                && let Some(on_new_window) = &self.ivars().on_new_window
            {
                on_new_window(url.to_string());
            }
            None
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn choose_files(
            &self,
            _webview: &WKWebView,
            wanted: &WKOpenPanelParameters,
            _frame: &WKFrameInfo,
            done: &DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            panel.setCanChooseFiles(true);
            // SAFETY: plain getters of live parameters, on the main thread.
            unsafe {
                panel.setAllowsMultipleSelection(wanted.allowsMultipleSelection());
                panel.setCanChooseDirectories(wanted.allowsDirectories());
            }
            if panel.runModal() == NSModalResponseOK {
                done.call((Retained::as_ptr(&panel.URLs()).cast_mut(),));
            } else {
                done.call((null_mut(),));
            }
        }
    }
);

impl PageUi {
    fn new(mtm: MainThreadMarker, ivars: Ivars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: NSObject's `init`.
        unsafe { msg_send![super(this), init] }
    }
}

/// Answers for the pages of `webview` from now on; call it before the first load. The
/// addresses pages ask to open in a new window go to `on_new_window`; none drops them.
pub fn install(webview: &wry::WebView, on_new_window: Option<NewWindowHandler>) {
    static KEY: u8 = 0;
    let page = webview.webview();
    let ui = PageUi::new(page.mtm(), Ivars { on_new_window });
    // SAFETY: on the main thread. WebKit holds its delegate weakly and allows what it
    // finds no delegate for by its own rules, so the web view owns this one: it answers
    // for as long as the page can ask. It holds no reference back.
    unsafe {
        objc2::ffi::objc_setAssociatedObject(
            Retained::as_ptr(&page).cast_mut().cast(),
            (&raw const KEY).cast(),
            Retained::as_ptr(&ui).cast_mut().cast(),
            objc2::ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
        );
        page.setUIDelegate(Some(ProtocolObject::from_ref(&*ui)));
    }
}
