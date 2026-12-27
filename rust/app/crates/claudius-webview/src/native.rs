//! The real web views: wry (WKWebView on macOS) through gpui-webview. Built and linked
//! with the app; nothing in the tests calls into here (a web view needs a real window,
//! which would show on screen): the tests run the same decisions from
//! [`crate::sandbox`] and [`crate::browser`] as data, and a fake [`PaneFactory`].

use std::time::Instant;

use anyhow::Context as _;
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{App, Bounds, Pixels, Task, Window};

use crate::pane::{NativePane, PaneFactory, PaneSpec};
use crate::sandbox::{self, Nav, NewWindow, PaneConfig, Served};

/// The wry-backed [`PaneFactory`] the app installs.
pub struct WryPanes;

/// A pane's web view and the tasks that serve it (dropped with it).
struct WryPane {
    webview: gpui_webview::WebView,
    _links: Task<()>,
}

impl NativePane for WryPane {
    fn place(&mut self, bounds: Bounds<Pixels>, shown: bool) {
        let _ = self.webview.set_visible(shown);
        if shown && let Err(e) = self.webview.set_geometry(bounds, bounds) {
            eprintln!("[webview] couldn't place the preview: {e:#}");
        }
    }

    fn blur(&self) {
        let _ = self.webview.focus_parent();
    }
}

/// The wry builder for a pane, from its [`PaneConfig`] field by field: the scheme's
/// handler (`serve`: a request URI and the responder), the navigation policy (a denied
/// link goes to `links`), downloads refused, `window.open` denied, no IPC handler and
/// no initialization script.
fn pane_builder<'a>(
    config: &PaneConfig,
    serve: impl Fn(String, wry::RequestAsyncResponder) + 'static,
    links: mpsc::UnboundedSender<String>,
) -> wry::WebViewBuilder<'a> {
    debug_assert!(!config.ipc_handler && config.initialization_scripts.is_empty());
    debug_assert_eq!(config.new_windows, NewWindow::Deny);
    let downloads = config.downloads;
    wry::WebViewBuilder::new()
        .with_url(config.url.clone())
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
        .with_navigation_handler(move |url| match sandbox::pane_navigation(&url) {
            Nav::Allow => true,
            Nav::Deny { open } => {
                if let Some(url) = open {
                    let _ = links.unbounded_send(url);
                }
                false
            }
        })
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_download_started_handler(move |_, _| downloads)
}

impl PaneFactory for WryPanes {
    fn create(
        &self,
        spec: &PaneSpec,
        window: &mut Window,
        cx: &mut App,
    ) -> anyhow::Result<Box<dyn NativePane>> {
        let config = sandbox::pane_config(&spec.rel_path)
            .with_context(|| format!("{} has no preview URL", spec.rel_path))?;
        // The scheme: every request to the route of the pane's workspace, answered on
        // the main thread once the transport has it.
        let workspace = spec.workspace_id.clone();
        let server = spec.server.clone();
        let executor = cx.foreground_executor().clone();
        let serve = move |uri: String, responder: wry::RequestAsyncResponder| {
            let Some(route) = sandbox::route_for(&uri, &workspace) else {
                responder.respond(sandbox::response(Some(Served {
                    status: 404,
                    content_type: Some("text/plain; charset=utf-8".into()),
                    body: b"not found".to_vec(),
                })));
                return;
            };
            let Some(server) = server.as_ref() else {
                responder.respond(sandbox::response(None));
                return;
            };
            let answer = server(&route);
            executor
                .spawn(async move {
                    responder.respond(sandbox::response(answer.await.ok().flatten()));
                })
                .detach();
        };
        // A denied link: to the app's routing, one a second.
        let (links, mut denied) = mpsc::unbounded::<String>();
        let on_link = spec.on_link.clone();
        let links_task = cx.spawn(async move |cx| {
            let mut last = None;
            while let Some(url) = denied.next().await {
                let now = Instant::now();
                if !sandbox::may_open(last, now) {
                    continue;
                }
                last = Some(now);
                if let Some(on_link) = on_link.as_ref() {
                    cx.update(|cx| on_link(&url, cx));
                }
            }
        });
        let builder = pane_builder(&config, serve, links);
        let webview = gpui_webview::WebView::build(builder, window, cx)
            .with_context(|| format!("building the web view for {}", spec.title))?;
        Ok(Box::new(WryPane {
            webview,
            _links: links_task,
        }))
    }
}
