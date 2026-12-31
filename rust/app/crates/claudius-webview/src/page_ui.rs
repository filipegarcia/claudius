//! What a page asks of the app on macOS (GF855): Claudius's own `WKUIDelegate`, in place
//! of the one wry puts on a web view while it builds it (and never again).
//!
//! - the microphone and the camera: refused, for every page;
//! - a new window (`window.open`, `target=_blank`): never made here; its address goes to
//!   the in-app browser's routing, and nowhere from a preview;
//! - `alert`, `confirm` and `prompt` (GF852): a question on the page's window
//!   ([`Sheets`]) in the in-app browser; closed at once in a preview, whose sandbox has
//!   no dialogs either;
//! - a file chooser: the system's open panel.
//!
//! A web view has one question up at a time: another one asked meanwhile is closed at
//! once. The question goes, answered as closed, when its [`PageUi`] is dropped.
//!
//! WebKit reads which methods a delegate has when it is set, and answers for the ones it
//! lacks; so every method wry's has is here.

use std::cell::{Cell, RefCell};
use std::ptr::{NonNull, null_mut};
use std::rc::Rc;

use block2::DynBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, Message as _};
use objc2::{define_class, msg_send};
use objc2_app_kit::{NSModalResponseOK, NSOpenPanel, NSWindow};
use objc2_foundation::{NSArray, NSRange, NSString, NSURL};
use objc2_web_kit::{
    WKFrameInfo, WKMediaCaptureType, WKNavigationAction, WKOpenPanelParameters,
    WKPermissionDecision, WKSecurityOrigin, WKUIDelegate, WKWebView, WKWebViewConfiguration,
    WKWindowFeatures,
};
use wry::WebViewExtMacOS as _;

use crate::dialogs::{Answer, Dialogs, Kind, Question, Reply};

/// Told the address a page asks to open in a new window.
pub type NewWindowHandler = Box<dyn Fn(String)>;

/// What the pages of a web view may ask for.
#[derive(Default)]
pub struct Requests {
    /// Where new windows' addresses go; none drops them.
    pub on_new_window: Option<NewWindowHandler>,
    /// Whether the pages' dialogs show.
    pub dialogs: bool,
}

/// Takes the user's answer.
pub type Done<T> = Box<dyn FnOnce(T)>;

/// Takes a question off the screen. Safe to call inside a GPUI update.
pub type TakeDown = Box<dyn FnOnce()>;

/// Puts a page's question on its window: [`crate::sheets::AppKit`], or a check's stand-in.
pub trait Sheets {
    /// `offer_silence`: with the choice of no more dialogs ([`Answer::silence`]).
    fn ask(
        &self,
        question: &Question,
        offer_silence: bool,
        window: &NSWindow,
        done: Done<Answer>,
    ) -> TakeDown;
}

/// The question on the screen.
struct Open {
    /// Answers the page as if the user had closed the question.
    close: Box<dyn FnOnce()>,
    take_down: Option<TakeDown>,
}

struct Ivars {
    requests: Requests,
    sheets: Rc<dyn Sheets>,
    dialogs: RefCell<Dialogs>,
    open: RefCell<Option<Open>>,
    /// The web view is going: nothing more is asked.
    closed: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing rules, and this type has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "ClaudiusPageUIDelegate"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: each method has the protocol's signature.
    unsafe impl WKUIDelegate for Delegate {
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
                && let Some(on_new_window) = &self.ivars().requests.on_new_window
            {
                on_new_window(url.to_string());
            }
            None
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alert(
            &self,
            webview: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            done: &DynBlock<dyn Fn()>,
        ) {
            let done = done.copy();
            let reply = Reply::new(Answer::default(), move |_| done.call(()));
            self.ask(webview, frame, message, Kind::Alert, reply);
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirm(
            &self,
            webview: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            done: &DynBlock<dyn Fn(Bool)>,
        ) {
            let done = done.copy();
            let reply = Reply::new(Answer::default(), move |a: Answer| {
                done.call((Bool::new(a.ok),));
            });
            self.ask(webview, frame, message, Kind::Confirm, reply);
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompt(
            &self,
            webview: &WKWebView,
            message: &NSString,
            text: Option<&NSString>,
            frame: &WKFrameInfo,
            done: &DynBlock<dyn Fn(*mut NSString)>,
        ) {
            let done = done.copy();
            let reply = Reply::new(Answer::default(), move |a: Answer| {
                let text = a.ok.then(|| NSString::from_str(&a.text));
                done.call((text
                    .as_deref()
                    .map_or(null_mut(), |t| std::ptr::from_ref(t).cast_mut()),));
            });
            let kind = Kind::Prompt(text.map(lossy).unwrap_or_default());
            self.ask(webview, frame, message, kind, reply);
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

/// A string of the page's, which may hold half a surrogate pair (`"\ud800"`): that has no
/// UTF-8, so it is read as UTF-16.
pub(crate) fn lossy(s: &NSString) -> String {
    let mut units = vec![0u16; s.length()];
    // SAFETY: the buffer holds the whole range (a dangling one is only for no units).
    unsafe {
        s.getCharacters_range(
            NonNull::new_unchecked(units.as_mut_ptr()),
            NSRange::new(0, units.len()),
        );
    }
    String::from_utf16_lossy(&units)
}

impl Delegate {
    fn new(mtm: MainThreadMarker, ivars: Ivars) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ivars);
        // SAFETY: NSObject's `init`.
        unsafe { msg_send![super(this), init] }
    }

    /// Asks the user a dialog of the page's, unless its pages may show none.
    fn ask(
        &self,
        webview: &WKWebView,
        frame: &WKFrameInfo,
        message: &NSString,
        kind: Kind,
        reply: Reply<Answer>,
    ) {
        if !self.ivars().requests.dialogs {
            return;
        }
        self.show(webview, reply, |sheets, window, done| {
            let offer = self.ivars().dialogs.borrow_mut().may_ask()?;
            // SAFETY: plain getters of a live frame, on the main thread.
            let (host, port) = unsafe {
                let origin = frame.securityOrigin();
                (lossy(&origin.host()), origin.port())
            };
            let question = Question::new(&host, port, &lossy(message), kind);
            let this = Weak::from_retained(&self.retain());
            let done = Box::new(move |answer: Answer| {
                if answer.silence
                    && let Some(this) = this.load()
                {
                    this.ivars().dialogs.borrow_mut().silence();
                }
                done(answer);
            });
            Some(sheets.ask(&question, offer, window, done))
        });
    }

    /// Puts a question up on the page's window, `reply` waiting for its answer. With no
    /// window, or another question up, or none put up, the reply is that of a closed one.
    fn show<T: 'static>(
        &self,
        webview: &WKWebView,
        reply: Reply<T>,
        put_up: impl FnOnce(&dyn Sheets, &NSWindow, Done<T>) -> Option<TakeDown>,
    ) {
        let ivars = self.ivars();
        if ivars.closed.get() || ivars.open.borrow().is_some() {
            return;
        }
        let Some(window) = webview.window() else {
            return;
        };
        let reply = Rc::new(Cell::new(Some(reply)));
        let waiting = reply.clone();
        let close = Box::new(move || drop(waiting.take()));
        ivars.open.replace(Some(Open {
            close,
            take_down: None,
        }));
        let this = Weak::from_retained(&self.retain());
        let done = Box::new(move |answer| {
            // Answered: nothing is up any more. After `close` there is no reply left.
            let Some(reply) = reply.take() else { return };
            if let Some(this) = this.load() {
                this.ivars().open.take();
            }
            reply.send(answer);
        });
        match put_up(&*ivars.sheets, &window, done) {
            Some(take_down) => {
                if let Some(open) = ivars.open.borrow_mut().as_mut() {
                    open.take_down = Some(take_down);
                }
            }
            None => self.close_open(),
        }
    }

    /// Answers the question that is up as closed, and takes it down.
    fn close_open(&self) {
        let open = self.ivars().open.take();
        if let Some(open) = open {
            (open.close)();
            if let Some(take_down) = open.take_down {
                take_down();
            }
        }
    }
}

/// Keeps a web view's questions; keep it as long as the web view. Dropped, it closes the
/// one that is up, and every later one at once.
pub struct PageUi(Retained<Delegate>);

impl Drop for PageUi {
    fn drop(&mut self) {
        self.0.ivars().closed.set(true);
        self.0.close_open();
    }
}

/// Answers for the pages of `webview` from now on; call it before the first load.
pub fn install(webview: &wry::WebView, requests: Requests, sheets: Rc<dyn Sheets>) -> PageUi {
    static KEY: u8 = 0;
    let page = webview.webview();
    let delegate = Delegate::new(
        page.mtm(),
        Ivars {
            requests,
            sheets,
            dialogs: RefCell::default(),
            open: RefCell::default(),
            closed: Cell::new(false),
        },
    );
    // SAFETY: on the main thread. WebKit holds its delegate weakly and allows what it
    // finds no delegate for by its own rules, so the web view owns this one: it answers
    // for as long as the page can ask. It holds no reference back.
    unsafe {
        objc2::ffi::objc_setAssociatedObject(
            Retained::as_ptr(&page).cast_mut().cast(),
            (&raw const KEY).cast(),
            Retained::as_ptr(&delegate).cast_mut().cast(),
            objc2::ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
        );
        page.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    }
    PageUi(delegate)
}
