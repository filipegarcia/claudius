//! The in-app browser (U18e): `electron/ipc/in-app-browser.ts` as a window of its own
//! holding a wry web view.
//!
//! When Settings → Link target is "In-app viewer" and a clicked link is `http(s)`,
//! `link_target::open` calls the app's in-app handler, which opens a new window here
//! (one per link, as the TS: no reused "preview" window). The window is deliberately
//! apart from Claudius ([`BrowserConfig`]):
//!
//! - its own **non-persistent** data store (the decision; the TS used a named
//!   `persist:in-app-viewer` partition): nothing a site stores outlives the window or
//!   meets the app;
//! - **no IPC handler and no injected script**: the page has no channel to the app
//!   (wry defines `window.ipc`, but its `postMessage` targets a handler that is never
//!   registered);
//! - standard OS chrome, 1100 x 800 (at least 400 x 300), white, titled by the URL
//!   and then by the page's `<title>`, or by the URL it navigated to when the page sets
//!   none ([`title_on_change`], [`title_on_navigate`]);
//! - a `window.open` inside it is denied and routed per click ([`child_open`], the
//!   TS's recursive `setWindowOpenHandler`): an `http(s)` URL opens another viewer while
//!   the preference is still "in-app", else goes to the OS; a non-web URL goes to the
//!   OS only when `safe_external_url` allows it (`mailto:`), else is refused;
//! - a navigation to a non-web scheme is denied ([`browser_navigation`]); a `mailto:`
//!   one goes to the OS as a link click would, at most once a second.
//!
//! On macOS what a page asks of the app past that goes through `crate::page_ui`: the
//! microphone and the camera are refused, and a page's `alert`, `confirm` and `prompt`
//! ask on its window, naming the site. Its file chooser opens there too.
//!
//! Differences: downloads are refused (Electron asks where to save; there is no
//! download UI here), and the window shows at once on a white page rather than at
//! `ready-to-show`. Nothing here runs in the tests (a window would appear on screen):
//! the policies are pure functions, tested below.

use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FocusHandle, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Task, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, div, px, size, white,
};

use crate::sandbox::{Nav, NewWindow};

/// The window's size and its minimum (`new BrowserWindow({ width: 1100, height: 800,
/// minWidth: 400, minHeight: 300 })`).
pub const WIDTH: f32 = 1100.;
pub const HEIGHT: f32 = 800.;
pub const MIN_WIDTH: f32 = 400.;
pub const MIN_HEIGHT: f32 = 300.;

/// `isHttpUrl` (`electron/ipc/link-target.ts`): only `http://` and `https://` render
/// in the viewer (case-sensitive, as the TS's `startsWith`).
pub fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Every setting the browser's web view and window get, as data.
#[derive(Clone, Debug, PartialEq)]
pub struct BrowserConfig {
    pub url: String,
    /// The window's first title: the URL (`title: url`).
    pub title: String,
    /// A non-persistent data store of its own.
    pub incognito: bool,
    pub devtools: bool,
    pub ipc_handler: bool,
    pub initialization_scripts: Vec<String>,
    /// `window.open`: denied, the URL routed by [`child_open`].
    pub new_windows: NewWindow,
    pub downloads: bool,
    /// Standard OS chrome: no transparent titlebar, no moved traffic lights.
    pub transparent_titlebar: bool,
    pub size: (f32, f32),
    pub min_size: (f32, f32),
}

/// The viewer's configuration for `url`; `None` unless it is `http(s)` (the TS returns
/// `null` and the caller opens the URL externally).
pub fn browser_config(url: &str) -> Option<BrowserConfig> {
    is_http_url(url).then(|| BrowserConfig {
        url: url.to_owned(),
        title: url.to_owned(),
        incognito: true,
        devtools: false,
        ipc_handler: false,
        initialization_scripts: Vec::new(),
        new_windows: NewWindow::Route,
        downloads: false,
        transparent_titlebar: false,
        size: (WIDTH, HEIGHT),
        min_size: (MIN_WIDTH, MIN_HEIGHT),
    })
}

/// Whether the viewer can show a page on this display server
/// (`App::compositor_name`): wry can't put one in a Wayland window (GF608).
pub fn can_show(compositor: &str) -> bool {
    !compositor.eq_ignore_ascii_case("wayland")
}

/// Where a URL a page inside the viewer asks to open goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildOpen {
    /// Another viewer window.
    InApp,
    /// The OS's handler, through `open_external` (U18c4's allowlist).
    External,
    /// Nowhere: logged and dropped.
    Refuse,
}

/// The viewer's `setWindowOpenHandler`, re-read per click: `in_app` is whether the
/// link-target preference is "in-app" now (a viewer opened earlier doesn't keep
/// hijacking clicks once the user switched back to the default browser).
pub fn child_open(url: &str, in_app: bool) -> ChildOpen {
    if !is_http_url(url) {
        return if claudius_context_menu::safe_external_url(url) {
            ChildOpen::External
        } else {
            ChildOpen::Refuse
        };
    }
    if in_app {
        ChildOpen::InApp
    } else {
        ChildOpen::External
    }
}

/// The viewer's navigation policy: web pages load (`http`, `https`, and the `about:` /
/// `blob:` / `data:` documents pages make for themselves); a navigation to any other
/// scheme is denied, and a `mailto:` one is handed on as a click on it would be.
pub fn browser_navigation(url: &str) -> Nav {
    let web = url::Url::parse(url)
        .is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "about" | "blob" | "data"));
    if web {
        return Nav::Allow;
    }
    Nav::Deny {
        open: (!is_http_url(url) && claudius_context_menu::safe_external_url(url))
            .then(|| url.to_owned()),
    }
}

/// `page-title-updated`: the page's title, when it has one.
pub fn title_on_change(title: &str) -> Option<String> {
    (!title.is_empty()).then(|| title.to_owned())
}

/// `did-navigate`: the URL navigated to, as a fallback title, while the window has no
/// title or still the URL it opened with.
pub fn title_on_navigate(current: &str, initial: &str, navigated: &str) -> Option<String> {
    (current.is_empty() || current == initial).then(|| navigated.to_owned())
}

/// Where the viewer sends a URL a page asks to open: the app's per-click routing
/// ([`child_open`] with its preference, then another viewer or `open_external`).
pub type ChildRouter = Rc<dyn Fn(&str, &mut App)>;

/// Decorates the viewer's root, e.g. with the app's Close Window action (⌘W).
pub type Chrome = Rc<dyn Fn(Div) -> Div>;

/// How often the viewer's page may hand a denied navigation to the link routing.
const OPEN_INTERVAL: Duration = Duration::from_secs(1);

/// Whether a viewer that last handed a URL on at `last` may hand another at `now`: a
/// page that navigates in a loop opens one page a second, not hundreds.
fn may_open(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= OPEN_INTERVAL)
}

/// What the page reports, from the web view's handlers to the window. Public for
/// `examples/browser_guard.rs`.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageEvent {
    Title(String),
    Navigated(String),
    /// A `window.open`.
    Child(String),
    /// A navigation to a non-web scheme that may go to the OS.
    External(String),
}

/// The viewer window's root: the web view, filling the window.
pub struct BrowserView {
    // First, so a question that is up is answered before its page goes.
    #[cfg(target_os = "macos")]
    _ui: Option<crate::page_ui::PageUi>,
    /// None when wry couldn't make it (the window closes).
    webview: Option<Entity<gpui_webview::WebView>>,
    focus: FocusHandle,
    initial: String,
    title: String,
    chrome: Chrome,
    _events: Task<()>,
    _keyboard: Option<Subscription>,
}

/// Gives the page its window's keyboard.
type TakeKeyboard = Rc<dyn Fn()>;

/// What the app shows in a strip under the page for a moment (the quit
/// warning, GF538). The page is a native view over all the window draws, so
/// it makes room instead.
#[derive(Clone, Copy)]
pub struct WindowNotice(pub fn(&App) -> Option<AnyElement>);

impl Global for WindowNotice {}

/// The strip's height.
const NOTICE: f32 = 128.;

impl Render for BrowserView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notice = cx.try_global::<WindowNotice>().copied();
        let notice = notice.and_then(|WindowNotice(el)| el(cx));
        let page = div()
            .debug_selector(|| "browser-page".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .children(self.webview.clone());
        let root = div().size_full().flex().flex_col().bg(white()).child(page);
        (self.chrome)(root.children(notice.map(|el| {
            div()
                .debug_selector(|| "browser-notice".into())
                .relative()
                .flex_none()
                .w_full()
                .h(px(NOTICE))
                .child(el)
        })))
        .track_focus(&self.focus)
    }
}

impl BrowserView {
    /// A viewer without its page, for the tests: they make no web view.
    #[doc(hidden)]
    pub fn blank(cx: &mut App) -> Self {
        Self {
            #[cfg(target_os = "macos")]
            _ui: None,
            webview: None,
            focus: cx.focus_handle(),
            initial: String::new(),
            title: String::new(),
            chrome: Rc::new(|root| root),
            _events: Task::ready(()),
            _keyboard: None,
        }
    }

    /// [`Self::blank`] with the app's `chrome`.
    #[doc(hidden)]
    pub fn blank_in(chrome: Chrome, cx: &mut App) -> Self {
        Self {
            chrome,
            ..Self::blank(cx)
        }
    }

    /// [`Self::blank`], `take` standing in for the page's own.
    #[doc(hidden)]
    pub fn blank_with_keyboard(
        take: TakeKeyboard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            _keyboard: Some(Self::page_has_keyboard(take, window, cx)),
            ..Self::blank(cx)
        }
    }

    /// The keys are the page's from the start, and again when the window is
    /// in front again: there is nothing else in it to type in (GF848).
    fn page_has_keyboard(
        take: TakeKeyboard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        let first = take.clone();
        window.defer(cx, move |_, _| first());
        cx.observe_window_activation(window, move |_, window, _| {
            if window.is_window_active() {
                take();
            }
        })
    }

    fn on_event(
        &mut self,
        event: PageEvent,
        last_external: &mut Option<Instant>,
        route: &ChildRouter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PageEvent::Title(t) => {
                if let Some(t) = title_on_change(&t) {
                    window.set_window_title(&t);
                    self.title = t;
                }
            }
            PageEvent::Navigated(url) => {
                if let Some(t) = title_on_navigate(&self.title, &self.initial, &url) {
                    window.set_window_title(&t);
                    self.title = t;
                }
            }
            PageEvent::Child(url) => route(&url, cx),
            PageEvent::External(url) => {
                let now = Instant::now();
                if may_open(*last_external, now) {
                    *last_external = Some(now);
                    route(&url, cx);
                }
            }
        }
    }
}

/// Opens `url` in a new viewer window (`openInAppBrowser`); `None` for a URL that
/// isn't `http(s)` (the caller opens it externally), where no page can show
/// ([`can_show`]) or when no window could be made. A page that fails to come up goes to
/// the OS's browser. `route` takes the URLs pages inside ask to open; `chrome` decorates
/// the root (the app's ⌘W).
pub fn open(
    url: &str,
    route: ChildRouter,
    chrome: Chrome,
    cx: &mut App,
) -> Option<WindowHandle<BrowserView>> {
    let config = browser_config(url).filter(|_| can_show(cx.compositor_name()))?;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(config.size.0), px(config.size.1)),
            cx,
        ))),
        window_min_size: Some(size(px(config.min_size.0), px(config.min_size.1))),
        titlebar: Some(TitlebarOptions {
            title: Some(config.title.clone().into()),
            appears_transparent: config.transparent_titlebar,
            traffic_light_position: None,
        }),
        ..Default::default()
    };
    let opened = cx.open_window(options, move |window, cx| {
        cx.new(|cx| {
            let (events, mut incoming) = mpsc::unbounded::<PageEvent>();
            let builder = browser_builder(&config, events.clone());
            #[cfg(target_os = "macos")]
            let mut ui = None;
            let built = gpui_webview::WebView::build(builder, window, cx).and_then(|webview| {
                #[cfg(target_os = "macos")]
                {
                    use crate::{page_ui, sheets};
                    crate::voiceover::include_pages(webview.raw());
                    let requests = page_requests(events);
                    let sheets = Rc::new(sheets::AppKit);
                    ui = Some(page_ui::install(webview.raw(), requests, sheets));
                }
                webview.raw().load_url(&config.url)?;
                Ok(webview)
            });
            let webview = match built {
                Ok(webview) => Some(cx.new(|_| webview)),
                Err(e) => {
                    eprintln!("[in-app-browser] no web view for {}: {e:#}", config.url);
                    window.remove_window();
                    claudius_context_menu::open_external(&config.url, cx);
                    None
                }
            };
            let events = cx.spawn_in(window, async move |this, cx| {
                let mut last_external = None;
                while let Some(event) = incoming.next().await {
                    let route = route.clone();
                    if this
                        .update_in(cx, |this: &mut BrowserView, window, cx| {
                            this.on_event(event, &mut last_external, &route, window, cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
            let keyboard = webview.as_ref().map(|view| {
                let page = view.read(cx).handle();
                let take = Rc::new(move || {
                    if let Err(e) = page.raw().focus() {
                        eprintln!("[in-app-browser] the page's keyboard: {e}");
                    }
                });
                BrowserView::page_has_keyboard(take, window, cx)
            });
            BrowserView {
                #[cfg(target_os = "macos")]
                _ui: ui,
                webview,
                focus: cx.focus_handle(),
                initial: config.url.clone(),
                title: config.title.clone(),
                chrome,
                _events: events,
                _keyboard: keyboard,
            }
        })
    });
    match opened {
        Ok(handle) => Some(handle),
        Err(e) => {
            eprintln!("[in-app-browser] couldn't open a window for {url}: {e:#}");
            None
        }
    }
}

/// The viewer's wry builder, from its [`BrowserConfig`]: a non-persistent store, no
/// devtools, no IPC handler, no initialization script, downloads refused, and every
/// page event sent to the window. It loads nothing yet: the page's address goes in
/// once what it may ask of the app is settled. Public for `examples/browser_guard.rs`.
#[doc(hidden)]
pub fn browser_builder<'a>(
    config: &BrowserConfig,
    events: mpsc::UnboundedSender<PageEvent>,
) -> wry::WebViewBuilder<'a> {
    debug_assert!(!config.ipc_handler && config.initialization_scripts.is_empty());
    let downloads = config.downloads;
    let (nav, child, title, load) = (events.clone(), events.clone(), events.clone(), events);
    wry::WebViewBuilder::new()
        .with_incognito(config.incognito)
        .with_devtools(config.devtools)
        .with_navigation_handler(move |url| match browser_navigation(&url) {
            Nav::Allow => true,
            Nav::Deny { open } => {
                if let Some(url) = open {
                    let _ = nav.unbounded_send(PageEvent::External(url));
                }
                false
            }
        })
        .with_new_window_req_handler(move |url, _| {
            let _ = child.unbounded_send(PageEvent::Child(url));
            wry::NewWindowResponse::Deny
        })
        .with_document_title_changed_handler(move |t| {
            let _ = title.unbounded_send(PageEvent::Title(t));
        })
        .with_on_page_load_handler(move |event, url| {
            if matches!(event, wry::PageLoadEvent::Started) {
                let _ = load.unbounded_send(PageEvent::Navigated(url));
            }
        })
        .with_download_started_handler(move |_, _| downloads)
}

/// What the viewer's pages may ask for: their dialogs show, and the windows they ask to
/// open are the window's [`PageEvent::Child`]. Public for `examples/browser_guard.rs`.
#[cfg(target_os = "macos")]
#[doc(hidden)]
pub fn page_requests(events: mpsc::UnboundedSender<PageEvent>) -> crate::page_ui::Requests {
    crate::page_ui::Requests {
        on_new_window: Some(Box::new(move |url| {
            let _ = events.unbounded_send(PageEvent::Child(url));
        })),
        dialogs: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wayland_window_shows_no_page() {
        assert!(!can_show("Wayland"));
        assert!(can_show("X11") && can_show(""));
    }

    #[test]
    fn the_viewer_opens_at_most_one_link_a_second() {
        let t0 = Instant::now();
        assert!(may_open(None, t0));
        assert!(!may_open(Some(t0), t0));
        assert!(!may_open(Some(t0), t0 + Duration::from_millis(999)));
        assert!(may_open(Some(t0), t0 + OPEN_INTERVAL));
        // A clock that went backwards never opens early.
        assert!(!may_open(Some(t0 + OPEN_INTERVAL), t0));
    }

    #[test]
    fn the_viewer_is_apart_from_the_app() {
        let config = browser_config("https://example.com/docs").unwrap();
        assert_eq!(
            config,
            BrowserConfig {
                url: "https://example.com/docs".into(),
                title: "https://example.com/docs".into(),
                incognito: true,
                devtools: false,
                ipc_handler: false,
                initialization_scripts: Vec::new(),
                new_windows: NewWindow::Route,
                downloads: false,
                transparent_titlebar: false,
                size: (1100., 800.),
                min_size: (400., 300.),
            }
        );
        // `openInAppBrowser` returns null for anything else.
        for url in [
            "mailto:a@b.test",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "HTTPS://EXAMPLE.COM",
            "",
        ] {
            assert_eq!(browser_config(url), None, "{url}");
        }
    }

    /// `setWindowOpenHandler` in `in-app-browser.ts`, branch by branch.
    #[test]
    fn a_child_window_follows_the_current_preference() {
        for url in ["https://example.com/a", "http://localhost:81/admin"] {
            assert_eq!(child_open(url, true), ChildOpen::InApp, "{url}");
            assert_eq!(child_open(url, false), ChildOpen::External, "{url}");
        }
        // Non-http: the OS only for what `isSafeExternalUrl` allows.
        for in_app in [true, false] {
            assert_eq!(
                child_open("mailto:hi@example.com", in_app),
                ChildOpen::External
            );
            for url in [
                "file:///Applications/Calculator.app",
                "javascript:alert(1)",
                "vscode://file/tmp/a.ts",
                "claudius://session/abc",
                "smb://evil.example/share",
                "data:text/html,<b>x</b>",
                "",
            ] {
                assert_eq!(child_open(url, in_app), ChildOpen::Refuse, "{url}");
            }
        }
    }

    #[test]
    fn the_viewer_navigates_the_web_only() {
        for url in [
            "https://example.com/",
            "http://example.com/a?b#c",
            "about:blank",
            "blob:https://example.com/uuid",
            "data:text/html,<p>x</p>",
        ] {
            assert_eq!(browser_navigation(url), Nav::Allow, "{url}");
        }
        assert_eq!(
            browser_navigation("mailto:hi@example.com"),
            Nav::Deny {
                open: Some("mailto:hi@example.com".into())
            }
        );
        for url in [
            "file:///etc/passwd",
            "vscode://file/tmp/a.ts",
            "claudius-preview://localhost/a.html",
            "x-apple.systempreferences:com.apple.preference.security",
            "",
        ] {
            assert_eq!(browser_navigation(url), Nav::Deny { open: None }, "{url}");
        }
    }

    #[test]
    fn the_title_follows_the_page() {
        assert_eq!(title_on_change("Docs").as_deref(), Some("Docs"));
        assert_eq!(title_on_change(""), None);
        let initial = "https://example.com/";
        // No `<title>` yet: the URL navigated to.
        assert_eq!(
            title_on_navigate(initial, initial, "https://example.com/next").as_deref(),
            Some("https://example.com/next")
        );
        assert_eq!(
            title_on_navigate("", initial, "https://example.com/next").as_deref(),
            Some("https://example.com/next")
        );
        // A page's own title stays.
        assert_eq!(
            title_on_navigate("Docs", initial, "https://example.com/next"),
            None
        );
    }
}
