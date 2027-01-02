//! The real web views: wry (WKWebView on macOS) through gpui-webview. Built and linked
//! with the app; nothing in the tests calls into here (a web view needs a real window,
//! which would show on screen): the tests run the same decisions from
//! [`crate::sandbox`] and [`crate::browser`] as data, and a fake [`PaneFactory`].

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use anyhow::Context as _;
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{App, Bounds, Pixels, Task, Window};

use crate::pane::{NativePane, PaneFactory, PaneSpec};
use crate::sandbox::{self, Gesture, Nav, NewWindow, PaneConfig};

/// The wry-backed [`PaneFactory`] the app installs.
pub struct WryPanes;

/// A pane's web view and the tasks that serve it (dropped with it).
struct WryPane {
    // First, so a question that is up is answered before its page goes.
    #[cfg(target_os = "macos")]
    _ui: crate::page_ui::PageUi,
    // Before the web view, whose place among the views it changes.
    #[cfg(target_os = "macos")]
    _keys: crate::mac::KeyGuard,
    webview: Rc<gpui_webview::WebView>,
    _links: Task<()>,
    #[cfg(target_os = "macos")]
    _load: Task<()>,
    #[cfg(target_os = "macos")]
    _clicks: Option<crate::mac::Clicks>,
    #[cfg(target_os = "macos")]
    _presses: Option<crate::mac::Clicks>,
}

impl NativePane for WryPane {
    fn place(&mut self, bounds: Bounds<Pixels>, zoom: f32, shown: bool) {
        let zoom = f64::from(zoom);
        if self.webview.zoom() != zoom
            && let Err(e) = self.webview.set_zoom(zoom)
        {
            eprintln!("[webview] couldn't zoom the preview: {e:#}");
        }
        let _ = self.webview.set_visible(shown);
        if shown && let Err(e) = self.webview.set_geometry(bounds, bounds) {
            eprintln!("[webview] couldn't place the preview: {e:#}");
        }
    }

    fn blur(&self) {
        let _ = self.webview.focus_parent();
    }

    #[cfg(target_os = "macos")]
    fn has_keyboard(&self) -> bool {
        crate::mac::has_keyboard(self.webview.raw())
    }

    #[cfg(target_os = "macos")]
    fn edit(&self, edit: crate::pane::Edit) {
        crate::mac::edit(self.webview.raw(), edit);
    }
}

/// The wry builder for a pane, from its [`PaneConfig`] field by field: the scheme's
/// handler (`serve`: a request URI and the responder), the navigation policy (a denied
/// link the user clicked goes to `links`), downloads refused, `window.open` denied, no
/// IPC handler and no initialization script. It loads nothing yet: the page's address
/// ([`PaneConfig::url`]) goes in once the web view's rules are on. Public for
/// `examples/preview_guard.rs`.
#[doc(hidden)]
pub fn pane_builder<'a>(
    config: &PaneConfig,
    serve: impl Fn(String, wry::RequestAsyncResponder) + 'static,
    gesture: Rc<RefCell<Gesture>>,
    links: mpsc::UnboundedSender<String>,
) -> wry::WebViewBuilder<'a> {
    debug_assert!(!config.ipc_handler && config.initialization_scripts.is_empty());
    debug_assert_eq!(config.new_windows, NewWindow::Deny);
    let downloads = config.downloads;
    let builder = wry::WebViewBuilder::new()
        .with_visible(config.visible)
        .with_incognito(config.incognito)
        .with_devtools(config.devtools)
        .with_hotkeys_zoom(config.hotkeys_zoom)
        .with_back_forward_navigation_gestures(config.back_forward_gestures)
        .with_autoplay(config.autoplay)
        .with_clipboard(config.clipboard)
        .with_asynchronous_custom_protocol(config.scheme.into(), move |_, request, responder| {
            serve(request.uri().to_string(), responder)
        })
        .with_navigation_handler(move |url| {
            match sandbox::follow(&url, &mut gesture.borrow_mut(), Instant::now()) {
                Nav::Allow => true,
                Nav::Deny { open } => {
                    if let Some(url) = open {
                        let _ = links.unbounded_send(url);
                    }
                    false
                }
            }
        })
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_download_started_handler(move |_, _| downloads);
    // A force click would load the link's page past this page's rules.
    #[cfg(target_os = "macos")]
    let builder = wry::WebViewBuilderExtDarwin::with_allow_link_preview(builder, false);
    builder
}

/// Previews need the guards of `crate::mac`.
const MAC_ONLY: &str =
    "HTML previews are shown on macOS only. Open the file in your browser to see it.";

impl PaneFactory for WryPanes {
    fn unavailable(&self) -> Option<&'static str> {
        cfg!(not(target_os = "macos")).then_some(MAC_ONLY)
    }

    fn create(
        &self,
        spec: &PaneSpec,
        window: &mut Window,
        cx: &mut App,
    ) -> anyhow::Result<Box<dyn NativePane>> {
        // The guards of [`crate::mac`] are part of what a preview is shown with.
        if cfg!(not(target_os = "macos")) {
            anyhow::bail!("HTML previews are shown on macOS only");
        }
        let config = sandbox::pane_config(&spec.rel_path, spec.remote)
            .with_context(|| format!("{} has no preview URL", spec.rel_path))?;
        // The scheme: every request to the route of the pane's workspace, answered on
        // the main thread once the transport has it.
        let (page, app) = (spec.clone(), cx.to_async());
        let executor = cx.foreground_executor().clone();
        let serve = move |uri: String, responder: wry::RequestAsyncResponder| {
            let answer = crate::pane::serve(page.clone(), uri, app.clone());
            executor
                .spawn(async move { responder.respond(answer.await) })
                .detach();
        };
        // A link the user clicked: to the app's routing.
        let (links, mut clicked) = mpsc::unbounded::<String>();
        let on_link = spec.on_link.clone();
        let links_task = cx.spawn(async move |cx| {
            while let Some(url) = clicked.next().await {
                if let Some(on_link) = on_link.as_ref() {
                    cx.update(|cx| on_link(&url, cx));
                }
            }
        });
        let gesture = Rc::new(RefCell::new(Gesture::default()));
        let builder = pane_builder(&config, serve, gesture.clone(), links);
        let webview = gpui_webview::WebView::build(builder, window, cx)
            .with_context(|| format!("building the web view for {}", spec.title))?;
        let webview = Rc::new(webview);
        #[cfg(target_os = "macos")]
        {
            use crate::{mac, page_ui, sheets};
            crate::voiceover::include_pages(webview.raw());
            let requests = page_ui::Requests::default();
            let ui = page_ui::install(webview.raw(), requests, Rc::new(sheets::AppKit));
            if !config.webrtc && !mac::webrtc_off(webview.raw()) {
                anyhow::bail!("this WebKit has no switch for WebRTC");
            }
            let clicks = mac::watch_clicks(webview.raw(), gesture);
            let presses = spec
                .on_press
                .clone()
                .and_then(|on_press| mac::watch_presses(webview.raw(), on_press));
            let keys = mac::stop_keys(webview.raw());
            // The page loads once its rules are on, and not at all without them.
            let rules = config.rules.map(mac::compile_rules);
            let (view, url) = (Rc::downgrade(&webview), config.url);
            let load = cx.spawn(async move |_| {
                let rules = match rules {
                    Some(rules) => match rules.await.ok().flatten() {
                        Some(rules) => Some(rules),
                        None => {
                            eprintln!("[webview] no content rules, so no preview of {url}");
                            return;
                        }
                    },
                    None => None,
                };
                let Some(view) = view.upgrade() else { return };
                if let Some(rules) = rules {
                    mac::add_rules(view.raw(), &rules);
                }
                if let Err(e) = view.raw().load_url(&url) {
                    eprintln!("[webview] couldn't load {url}: {e:#}");
                }
            });
            Ok(Box::new(WryPane {
                _ui: ui,
                _keys: keys,
                webview,
                _links: links_task,
                _load: load,
                _clicks: clicks,
                _presses: presses,
            }))
        }
        // Elsewhere nothing tells the user's click, so the page's links open nothing.
        #[cfg(not(target_os = "macos"))]
        {
            webview
                .raw()
                .load_url(&config.url)
                .with_context(|| format!("loading {}", config.url))?;
            Ok(Box::new(WryPane {
                webview,
                _links: links_task,
            }))
        }
    }
}
