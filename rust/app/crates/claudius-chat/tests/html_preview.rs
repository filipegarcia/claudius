//! A Write's HTML preview in the transcript (U06c): the `<iframe>` is a
//! sandboxed web view pane, made while the frame is in view and dropped
//! when the list scrolls it away or the card collapses (`LazyPreview`), in
//! a headless GPUI window (`TestAppContext`, CoreText). No web view is
//! made: the pane factory is a fake that logs what the pane asks of it and
//! checks the spec the real one would build the web view from.
//! A reply's HTML preview card (U21p11f3) makes the same pane, from the
//! card's model, only while it is open and only for a workspace page.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use claudius_chat::TranscriptView;
use claudius_chat::cards::FileLink;
use claudius_chat::fixture::{CARDS_ROOT, DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::inline_code::InlineLinkBase;
use claudius_chat::markdown_preview::{PreviewSource, resolve_preview};
use claudius_chat::script::Script;
use claudius_chat::view::html_frame;
use claudius_gpui_theme::ThemeName;
use claudius_webview::sandbox::{self, NewWindow, Served};
use claudius_webview::{NativePane, PaneFactory, PaneSpec, PreviewServer, set_factory};
use futures::channel::oneshot;
use gpui::{
    App, Bounds, Entity, ListOffset, Modifiers, Pixels, TestAppContext, TestDispatcher,
    VisualTestContext, Window, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

type Log = Rc<RefCell<Vec<String>>>;

struct FakePane {
    log: Log,
}

impl NativePane for FakePane {
    fn place(&mut self, _: Bounds<Pixels>, _: f32, shown: bool) {
        self.log
            .borrow_mut()
            .push(if shown { "shown" } else { "hidden" }.into());
    }

    fn blur(&self) {}
}

impl Drop for FakePane {
    fn drop(&mut self) {
        self.log.borrow_mut().push("drop".into());
    }
}

/// Logs each web view asked for, after checking what the wry factory would
/// build it from: the sandbox, the route, the server and the link routing.
struct FakeFactory {
    log: Log,
}

impl PaneFactory for FakeFactory {
    fn create(
        &self,
        spec: &PaneSpec,
        _: &mut Window,
        cx: &mut App,
    ) -> anyhow::Result<Box<dyn NativePane>> {
        // What `claudius_webview::native` builds the web view from: no
        // channel to the app (no IPC handler, no injected script), an
        // opaque origin, no windows.
        let config = sandbox::pane_config(&spec.rel_path, spec.remote).expect("a pane URL");
        assert!(!config.ipc_handler && config.initialization_scripts.is_empty());
        assert!(config.incognito && !config.devtools && !config.downloads);
        assert_eq!(config.new_windows, NewWindow::Deny);
        assert!(config.csp.starts_with("sandbox allow-scripts;"));
        // Its scheme serves the preview route of the card's workspace only.
        let route =
            sandbox::route_for(&config.url, &spec.workspace_id, &spec.rel_path).expect("a route");
        assert_eq!(
            sandbox::route_for(
                "claudius-preview://localhost/../../api/sessions",
                "w",
                "a.html"
            )
            .as_deref(),
            Some("/api/workspaces/w/files/preview/api/sessions")
        );
        // Over the view's server, and a followed link goes where a click on
        // a link goes.
        let page = claudius_webview::serve(spec.clone(), config.url.clone(), cx.to_async());
        let log = self.log.clone();
        cx.foreground_executor()
            .spawn(async move {
                let page = page.await;
                let policy = page.headers()["content-security-policy"].to_str().unwrap();
                if policy.contains("https:") {
                    log.borrow_mut().push("remote content on".into());
                }
            })
            .detach();
        if let Some(on_link) = spec.on_link.as_ref() {
            on_link("https://example.com/from-the-page", cx);
        }
        self.log.borrow_mut().push(format!(
            "create {} {} {route}",
            spec.workspace_id, spec.title
        ));
        Ok(Box::new(FakePane {
            log: self.log.clone(),
        }))
    }
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_context_menu::init(cx);
    });
    cx
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

/// Forty prompts, then a Write of `site/page.html`: the card is the last
/// row, in view at the bottom, and far from the top.
fn lines() -> Vec<EventLine> {
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    for i in 0..40 {
        s.user(&format!("Prompt number {i}, long enough to take a line."));
    }
    s.tool(
        "msg_1",
        "toolu_1",
        "Write",
        json!({"file_path": format!("{CARDS_ROOT}/site/page.html"), "content": "<p>page</p>"}),
    );
    s.tool_result("toolu_1", "File created successfully.", false);
    s.lines()
}

struct Ui<'a> {
    view: Entity<TranscriptView>,
    cx: &'a mut VisualTestContext,
    log: Log,
}

impl Ui<'_> {
    fn take(&mut self) -> Vec<String> {
        settle(self.cx);
        std::mem::take(&mut *self.log.borrow_mut())
    }

    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(b.center(), Modifiers::default());
        settle(self.cx);
    }

    fn scroll_to(&mut self, item_ix: usize) {
        let list = self.view.read_with(self.cx, |v, _| v.list_state().clone());
        list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(0.),
        });
        self.view.update(self.cx, |_, cx| cx.notify());
    }
}

fn open(app: &mut TestAppContext) -> Ui<'_> {
    let log: Log = Rc::default();
    let factory = Rc::new(FakeFactory { log: log.clone() });
    app.update(|cx| set_factory(Some(factory), cx));
    let src = FixtureTranscripts::new();
    src.insert("s", &lines());
    let source: Arc<dyn claudius_chat::TranscriptSource> = Arc::new(src);
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_file_link(
            Some(FileLink {
                workspace_id: "w".into(),
                cwd: CARDS_ROOT.into(),
            }),
            cx,
        );
        v
    });
    cx.simulate_resize(size(px(1000.), px(1000.)));
    settle(cx);
    Ui { view, cx, log }
}

#[test]
fn a_written_pages_preview_is_a_pane_while_it_is_in_view() {
    let mut app = app();
    let mut ui = open(&mut app);
    // HTML starts collapsed: no frame, no web view.
    assert!(ui.cx.debug_bounds("html-preview-frame").is_none());
    assert_eq!(ui.take(), Vec::<String>::new());
    // Expanded: the 300 px white frame, and its pane gets a web view of the
    // page through the preview route, shown.
    ui.click("file-preview-toggle");
    let frame = ui.cx.debug_bounds("html-preview-frame").expect("the frame");
    assert_eq!(f32::from(frame.size.height), 300.);
    assert_eq!(
        ui.take(),
        [
            "create w Preview of page.html /api/workspaces/w/files/preview/site/page.html",
            "shown"
        ]
    );
    // Scrolled to the top: the row leaves the list, the web view goes.
    ui.scroll_to(0);
    assert_eq!(ui.take(), ["drop"]);
    // Back at the bottom: a new one.
    ui.view.update(ui.cx, |v, cx| v.jump_to_latest(cx));
    assert_eq!(
        ui.take(),
        [
            "create w Preview of page.html /api/workspaces/w/files/preview/site/page.html",
            "shown"
        ]
    );
    // Collapsed: gone with the frame.
    ui.click("file-preview-toggle");
    assert!(ui.cx.debug_bounds("html-preview-frame").is_none());
    assert_eq!(ui.take(), ["drop"]);
}

/// The pane fetches over the server the host gave the view, and a link the
/// page follows goes through the app's click routing (U18e's link-target
/// router, which opens only what `safe_external_url` allows).
#[test]
fn the_pane_uses_the_views_server_and_the_apps_link_routing() {
    let mut app = app();
    let mut ui = open(&mut app);
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    let server: PreviewServer = Arc::new(move |route: &str| {
        log.lock().unwrap().push(route.to_owned());
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Some(Served {
            status: 200,
            content_type: Some("text/html".into()),
            body: b"<p>page</p>".to_vec(),
        }));
        rx
    });
    let routed: Rc<RefCell<Vec<String>>> = Rc::default();
    let links = routed.clone();
    ui.cx.update(|_, cx| {
        claudius_context_menu::set_click_opener(
            Some(Rc::new(move |url: &str, _: &mut App| {
                links.borrow_mut().push(url.to_owned())
            })),
            cx,
        )
    });
    ui.view.update(ui.cx, |v, cx| {
        v.set_preview_server(Some(server.clone()), cx)
    });
    ui.click("file-preview-toggle");
    assert_eq!(ui.take().len(), 2);
    assert_eq!(
        *asked.lock().unwrap(),
        ["/api/workspaces/w/files/preview/site/page.html"]
    );
    assert_eq!(*routed.borrow(), ["https://example.com/from-the-page"]);
    // The same server again remakes nothing.
    ui.view.update(ui.cx, |v, cx| {
        v.set_preview_server(Some(server.clone()), cx)
    });
    assert_eq!(ui.take(), Vec::<String>::new());
    assert_eq!(ui.cx.opened_url(), None);
}

/// A page that asks for something from the web loads without it, and says so
/// under its frame; "Load remote content" makes that one page again with it.
/// A page that asks for nothing shows no button.
#[test]
fn remote_content_waits_for_its_button() {
    let mut app = app();
    let mut ui = open(&mut app);
    let html = Arc::new(Mutex::new("<p>page</p><a href='https://x.test'>x</a>"));
    let body = html.clone();
    let server: PreviewServer = Arc::new(move |_: &str| {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Some(Served {
            status: 200,
            content_type: Some("text/html; charset=utf-8".into()),
            body: body.lock().unwrap().as_bytes().to_vec(),
        }));
        rx
    });
    ui.view
        .update(ui.cx, |v, cx| v.set_preview_server(Some(server), cx));
    ui.click("file-preview-toggle");
    ui.take();
    assert!(ui.cx.debug_bounds("html-preview-remote").is_none());

    // The page changed: shown again, it asks for an image.
    ui.click("file-preview-toggle");
    *html.lock().unwrap() = "<img src=https://x.test/a.png>";
    ui.click("file-preview-toggle");
    assert!(!ui.take().iter().any(|l| l == "remote content on"));
    let frame = ui.cx.debug_bounds("html-preview-frame").unwrap();
    let line = ui.cx.debug_bounds("html-preview-remote").unwrap();
    assert_eq!(f32::from(frame.size.height), 300.);
    assert!(line.origin.y >= frame.bottom(), "clear of the page");

    ui.click("html-preview-load-remote");
    let log = ui.take();
    assert!(log.iter().any(|l| l == "drop"), "{log:?}");
    assert!(log.iter().any(|l| l == "remote content on"), "{log:?}");
    assert!(ui.cx.debug_bounds("html-preview-remote").is_none());
}

/// A reply's `[page](site/page.html)` card: its pane shows that workspace
/// page through the very route the card's model names, while the card is
/// open; a closed card, a page outside the workspace and an image make none.
#[test]
fn a_reply_pages_pane_is_its_workspace_file_while_open() {
    let base = InlineLinkBase {
        workspace_id: "w".into(),
        cwd: "/repo".into(),
        agent_cwd: None,
    };
    let server: PreviewServer = Arc::new(|_: &str| oneshot::channel::<Option<Served>>().1);
    let mut card = resolve_preview("site/page.html", None, Some(&base)).unwrap();
    assert!(html_frame::reply_pane_spec(&card, Some(server.clone())).is_none());
    card.toggle();
    let spec = html_frame::reply_pane_spec(&card, Some(server.clone())).unwrap();
    assert_eq!(
        (spec.workspace_id.as_str(), spec.rel_path.as_str()),
        ("w", "site/page.html")
    );
    assert_eq!(spec.title.as_ref(), "Preview of page.html");
    assert!(Arc::ptr_eq(spec.server.as_ref().unwrap(), &server));
    assert!(spec.on_link.is_some());
    // The pane asks for what the TS's `<iframe src>` loads.
    let config = sandbox::pane_config(&spec.rel_path, spec.remote).unwrap();
    let PreviewSource::Html(Some(src)) = &card.source else {
        panic!("{:?}", card.source)
    };
    assert_eq!(
        sandbox::route_for(&config.url, &spec.workspace_id, &spec.rel_path).as_deref(),
        Some(src.as_str())
    );
    // Outside the workspace: the note, no pane.
    let mut remote = resolve_preview("/tmp/page.html", None, Some(&base)).unwrap();
    remote.toggle();
    assert_eq!(remote.source, PreviewSource::Html(None));
    assert!(html_frame::reply_pane_spec(&remote, Some(server.clone())).is_none());
    let mut image = resolve_preview("site/shot.png", None, Some(&base)).unwrap();
    image.toggle();
    assert!(html_frame::reply_pane_spec(&image, Some(server)).is_none());
}

/// GF608: where no preview can show, its place says so.
#[test]
fn a_preview_that_cant_show_says_so() {
    struct Nowhere;
    impl PaneFactory for Nowhere {
        fn unavailable(&self) -> Option<&'static str> {
            Some("Previews are shown elsewhere.")
        }
        fn create(
            &self,
            _: &PaneSpec,
            _: &mut Window,
            _: &mut App,
        ) -> anyhow::Result<Box<dyn NativePane>> {
            anyhow::bail!("not here")
        }
    }
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("file-preview-toggle");
    assert!(
        ui.cx.debug_bounds("html-preview-unavailable").is_none(),
        "this one can"
    );
    let frame = ui.cx.debug_bounds("html-preview-frame").unwrap();
    ui.cx
        .update(|_, cx| set_factory(Some(Rc::new(Nowhere)), cx));
    settle(ui.cx);
    let notice = ui.cx.debug_bounds("html-preview-unavailable").unwrap();
    assert!(notice.size.height > frame.size.height - px(4.));
}
