//! The pane's lifecycle and overlap rule in headless GPUI windows (U06c, U21p11f3).
//!
//! No web view is ever made: the factory is a fake that logs what the pane asks of it
//! (made, placed shown / hidden, dropped). The host is a clipped box (a scroll box's
//! content mask) with the pane at an offset, and optionally a cover drawn after it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use claudius_webview::{
    Edit, HtmlPane, KEY_CONTEXT, NativePane, PaneFactory, PaneSpec, PressHandler, PreviewServer,
    Served, set_factory,
};
use futures::channel::oneshot;
use gpui::{
    App, Bounds, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, deferred, div, px, size,
};

type Log = Rc<RefCell<Vec<String>>>;

struct FakePane {
    name: String,
    log: Log,
    keyboard: Rc<Cell<bool>>,
}

impl NativePane for FakePane {
    fn place(&mut self, b: Bounds<Pixels>, zoom: f32, shown: bool) {
        let at = if zoom == 1. {
            String::new()
        } else {
            format!(" at {zoom}")
        };
        self.log.borrow_mut().push(format!(
            "place {} {},{} {}x{} {}{at}",
            self.name,
            f32::from(b.origin.x),
            f32::from(b.origin.y),
            f32::from(b.size.width),
            f32::from(b.size.height),
            if shown { "shown" } else { "hidden" }
        ));
    }

    fn blur(&self) {
        self.log.borrow_mut().push(format!("blur {}", self.name));
        self.keyboard.set(false);
    }

    fn has_keyboard(&self) -> bool {
        self.keyboard.get()
    }

    fn edit(&self, edit: Edit) {
        self.log.borrow_mut().push(format!("edit {edit:?}"));
    }
}

impl Drop for FakePane {
    fn drop(&mut self) {
        self.log.borrow_mut().push(format!("drop {}", self.name));
    }
}

struct FakeFactory {
    log: Log,
    fail: bool,
    page: Rc<Page>,
}

/// The last page made: whether it has the keyboard, and what tells of a press in it.
#[derive(Default)]
struct Page {
    keyboard: Rc<Cell<bool>>,
    on_press: RefCell<Option<PressHandler>>,
}

impl Page {
    /// The user presses the mouse in the page, as `mac::watch_presses` tells it.
    fn press(&self) {
        self.keyboard.set(true);
        let on_press = self.on_press.borrow().clone().expect("a page");
        on_press();
    }
}

impl PaneFactory for FakeFactory {
    fn create(
        &self,
        spec: &PaneSpec,
        _: &mut Window,
        _: &mut App,
    ) -> anyhow::Result<Box<dyn NativePane>> {
        self.log
            .borrow_mut()
            .push(format!("create {}/{}", spec.workspace_id, spec.rel_path));
        if self.fail {
            anyhow::bail!("no web view here");
        }
        *self.page.on_press.borrow_mut() = spec.on_press.clone();
        Ok(Box::new(FakePane {
            name: spec.rel_path.clone(),
            log: self.log.clone(),
            keyboard: self.page.keyboard.clone(),
        }))
    }
}

/// A 800 x 600 clip at (0, 0); the 700 x 300 pane at (10, `top`) inside it.
#[derive(Clone, Copy, PartialEq)]
enum Cover {
    None,
    /// A menu drawn later (`deferred`, occluding), over the pane's middle.
    Menu,
    /// A sibling drawn after the pane in the same tree that blocks the mouse
    /// (the sticky prompt, the lightbox).
    Sibling,
    /// A later element that only hovers (no `occlude`): not a cover.
    HoverOnly,
    /// A menu away from the pane.
    Elsewhere,
}

struct Host {
    top: f32,
    open: bool,
    rel: &'static str,
    server: Option<PreviewServer>,
    cover: Cover,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pane = self.open.then(|| {
            div()
                .absolute()
                .top(px(self.top))
                .left(px(10.))
                .w(px(700.))
                .h(px(300.))
                .child(
                    HtmlPane::new(
                        "pane",
                        PaneSpec::new("ws", self.rel, format!("Preview of {}", self.rel))
                            .server(self.server.clone()),
                    )
                    .size_full(),
                )
        });
        let clip = div()
            .id("clip")
            .relative()
            .w(px(800.))
            .h(px(600.))
            .overflow_hidden()
            .children(pane);
        let cover = |top: f32, left: f32| {
            div()
                .absolute()
                .top(px(top))
                .left(px(left))
                .w(px(200.))
                .h(px(100.))
        };
        let root = div().relative().size_full().child(clip);
        match self.cover {
            Cover::None => root,
            Cover::Menu => root.child(deferred(cover(150., 300.).id("menu").occlude())),
            Cover::Sibling => root.child(cover(150., 300.).id("sticky").occlude()),
            Cover::HoverOnly => root.child(cover(150., 300.).id("hover").hover(|s| s.opacity(0.5))),
            Cover::Elsewhere => root.child(deferred(cover(700., 300.).id("menu").occlude())),
        }
    }
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    vcx.run_until_parked();
}

/// Draws until the pane asks for nothing more (a frame after a made web view or a
/// changed cover), then returns the log since the last call.
fn settle(vcx: &mut VisualTestContext, log: &Log) -> Vec<String> {
    for _ in 0..3 {
        draw(vcx);
    }
    std::mem::take(&mut *log.borrow_mut())
}

fn open(cx: &mut TestAppContext, fail: bool) -> (gpui::Entity<Host>, &mut VisualTestContext, Log) {
    open_page(cx, fail, Rc::default())
}

fn open_page(
    cx: &mut TestAppContext,
    fail: bool,
    page: Rc<Page>,
) -> (gpui::Entity<Host>, &mut VisualTestContext, Log) {
    let log: Log = Rc::default();
    let factory = Rc::new(FakeFactory {
        log: log.clone(),
        fail,
        page,
    });
    cx.update(|cx| set_factory(Some(factory), cx));
    let (host, vcx) = cx.add_window_view(|_, _| Host {
        top: 50.,
        open: true,
        rel: "site/index.html",
        server: None,
        cover: Cover::None,
    });
    vcx.simulate_resize(size(px(1000.), px(800.)));
    (host, vcx, log)
}

/// The OS places the page in window points, which the app's zoom scales: its
/// bounds and its content follow every zoom step, and a page made at one starts at it.
/// (On Linux the web view counts the zoom it was made at itself.)
#[cfg(not(target_os = "linux"))]
#[gpui::test]
fn a_page_follows_the_zoom(cx: &mut TestAppContext) {
    let (host, vcx, log) = open(cx, false);
    let zoomed = |vcx: &mut VisualTestContext, zoom: f32| {
        vcx.update(|window, cx| window.set_zoom_factor(zoom, cx));
        settle(vcx, &log)
    };
    vcx.simulate_resize(size(px(2000.), px(1600.)));
    settle(vcx, &log);
    assert_eq!(
        zoomed(vcx, 2.),
        ["place site/index.html 20,100 1400x600 shown at 2"]
    );
    assert_eq!(
        zoomed(vcx, 0.5),
        ["place site/index.html 5,25 350x150 shown at 0.5"]
    );
    assert_eq!(
        zoomed(vcx, 1.),
        ["place site/index.html 10,50 700x300 shown"]
    );
    // At the window's corner only the size and the content change.
    host.update(vcx, |h, cx| {
        h.top = 0.;
        cx.notify();
    });
    settle(vcx, &log);
    assert_eq!(
        zoomed(vcx, 1.5),
        ["place site/index.html 15,0 1050x450 shown at 1.5"]
    );
    host.update(vcx, |h, cx| {
        h.rel = "other.html";
        cx.notify();
    });
    assert_eq!(
        settle(vcx, &log),
        [
            "drop site/index.html",
            "create ws/other.html",
            "place other.html 15,0 1050x450 shown at 1.5"
        ]
    );
}

/// Create on reveal, hide while clipped, drop on scroll-out, make again on the way
/// back; a collapsed pane (not drawn) drops its web view.
#[gpui::test]
fn a_pane_lives_while_it_is_in_view(cx: &mut TestAppContext) {
    let (host, vcx, log) = open(cx, false);
    assert_eq!(
        settle(vcx, &log),
        [
            "create ws/site/index.html",
            "place site/index.html 10,50 700x300 shown"
        ]
    );
    // Nothing changes, nothing is asked.
    assert_eq!(settle(vcx, &log), Vec::<String>::new());
    // Scrolled half under the top edge: alive, hidden (a native view can't be clipped).
    host.update(vcx, |h, cx| {
        h.top = -100.;
        cx.notify();
    });
    assert_eq!(
        settle(vcx, &log),
        ["place site/index.html 10,-100 700x300 hidden"]
    );
    // Out of the clip: dropped.
    host.update(vcx, |h, cx| {
        h.top = 650.;
        cx.notify();
    });
    assert_eq!(settle(vcx, &log), ["drop site/index.html"]);
    // Back: a new one.
    host.update(vcx, |h, cx| {
        h.top = 250.;
        cx.notify();
    });
    assert_eq!(
        settle(vcx, &log),
        [
            "create ws/site/index.html",
            "place site/index.html 10,250 700x300 shown"
        ]
    );
    // Moved inside the clip: placed again, still shown.
    host.update(vcx, |h, cx| {
        h.top = 260.;
        cx.notify();
    });
    assert_eq!(
        settle(vcx, &log),
        ["place site/index.html 10,260 700x300 shown"]
    );
    // Another page under the same key: the old web view goes, a new one comes.
    host.update(vcx, |h, cx| {
        h.rel = "site/other.html";
        cx.notify();
    });
    assert_eq!(
        settle(vcx, &log),
        [
            "drop site/index.html",
            "create ws/site/other.html",
            "place site/other.html 10,260 700x300 shown"
        ]
    );
    // Collapsed (the card stops drawing the pane): the element's state goes, and the
    // web view with it, in that same frame.
    host.update(vcx, |h, cx| {
        h.open = false;
        cx.notify();
    });
    draw(vcx);
    assert_eq!(
        std::mem::take(&mut *log.borrow_mut()),
        ["drop site/other.html"]
    );
}

/// The overlap rule: a menu, popover or dialog drawn over the page (anything later in
/// the frame that takes the mouse there) hides it until it goes.
#[gpui::test]
fn a_cover_hides_the_page(cx: &mut TestAppContext) {
    let (host, vcx, log) = open(cx, false);
    settle(vcx, &log);
    for cover in [Cover::Menu, Cover::Sibling] {
        host.update(vcx, |h, cx| {
            h.cover = cover;
            cx.notify();
        });
        assert_eq!(
            settle(vcx, &log),
            ["place site/index.html 10,50 700x300 hidden"]
        );
        host.update(vcx, |h, cx| {
            h.cover = Cover::None;
            cx.notify();
        });
        assert_eq!(
            settle(vcx, &log),
            ["place site/index.html 10,50 700x300 shown"]
        );
    }
    // A cover elsewhere, or a later element that takes no mouse, hides nothing.
    for cover in [Cover::Elsewhere, Cover::HoverOnly] {
        host.update(vcx, |h, cx| {
            h.cover = cover;
            cx.notify();
        });
        assert_eq!(settle(vcx, &log), Vec::<String>::new());
    }
    // Covered while scrolled away and back: shown only when uncovered.
    host.update(vcx, |h, cx| {
        h.cover = Cover::Menu;
        h.top = -100.;
        cx.notify();
    });
    assert_eq!(
        settle(vcx, &log),
        ["place site/index.html 10,-100 700x300 hidden"]
    );
    host.update(vcx, |h, cx| {
        h.top = 50.;
        cx.notify();
    });
    assert_eq!(
        settle(vcx, &log),
        ["place site/index.html 10,50 700x300 hidden"]
    );
    host.update(vcx, |h, cx| {
        h.cover = Cover::None;
        cx.notify();
    });
    assert_eq!(
        settle(vcx, &log),
        ["place site/index.html 10,50 700x300 shown"]
    );
    // A menu left open while the page was away: its new web view starts hidden (no
    // frame of it over the menu).
    host.update(vcx, |h, cx| {
        h.cover = Cover::Menu;
        h.top = 650.;
        cx.notify();
    });
    assert_eq!(settle(vcx, &log), ["drop site/index.html"]);
    host.update(vcx, |h, cx| {
        h.top = 50.;
        cx.notify();
    });
    assert_eq!(
        settle(vcx, &log),
        [
            "create ws/site/index.html",
            "place site/index.html 10,50 700x300 hidden"
        ]
    );
}

/// Another server (the next chat's transport) is another page: the web view is made
/// again over it. The same server again keeps it.
#[gpui::test]
fn a_new_server_makes_a_new_page(cx: &mut TestAppContext) {
    let (host, vcx, log) = open(cx, false);
    settle(vcx, &log);
    let server = || -> PreviewServer { Arc::new(|_: &str| oneshot::channel::<Option<Served>>().1) };
    let (a, b) = (server(), server());
    let remade = [
        "drop site/index.html",
        "create ws/site/index.html",
        "place site/index.html 10,50 700x300 shown",
    ];
    host.update(vcx, |h, cx| {
        h.server = Some(a.clone());
        cx.notify();
    });
    assert_eq!(settle(vcx, &log), remade);
    host.update(vcx, |h, cx| {
        h.server = Some(a.clone());
        cx.notify();
    });
    assert_eq!(settle(vcx, &log), Vec::<String>::new());
    host.update(vcx, |h, cx| {
        h.server = Some(b.clone());
        cx.notify();
    });
    assert_eq!(settle(vcx, &log), remade);
}

/// No factory (the fixture, other crates' tests): no web view, ever. A factory that
/// fails is asked once, not every frame.
#[gpui::test]
fn without_a_factory_nothing_is_made(cx: &mut TestAppContext) {
    let (host, vcx, log) = open(cx, true);
    assert_eq!(settle(vcx, &log), ["create ws/site/index.html"]);
    host.update(vcx, |h, cx| {
        h.top = 60.;
        cx.notify();
    });
    assert_eq!(settle(vcx, &log), Vec::<String>::new());
    vcx.update(|_, cx| set_factory(None, cx));
    host.update(vcx, |h, cx| {
        h.rel = "b.html";
        cx.notify();
    });
    assert_eq!(settle(vcx, &log), Vec::<String>::new());
}

/// Whether the page has GPUI's focus.
fn page_focused(vcx: &mut VisualTestContext) -> bool {
    vcx.update(|window, _| {
        window
            .context_stack()
            .iter()
            .any(|c| c.contains(KEY_CONTEXT))
    })
}

/// GF847: a press in the page gives it the focus, and the focus going elsewhere gives
/// the keyboard back.
#[gpui::test]
fn the_focus_and_the_keyboard_go_together(cx: &mut TestAppContext) {
    let page = Rc::new(Page::default());
    let (_host, vcx, log) = open_page(cx, false, page.clone());
    let other = vcx.update(|_, cx| cx.focus_handle());
    vcx.update(|window, cx| window.focus(&other, cx));
    settle(vcx, &log);
    page.press();
    vcx.run_until_parked();
    assert!(!vcx.update(|window, _| other.is_focused(window)));
    assert!(page_focused(vcx));
    assert_eq!(settle(vcx, &log), Vec::<String>::new(), "it keeps both");

    vcx.update(|window, cx| window.focus(&other, cx));
    vcx.run_until_parked();
    assert!(!page_focused(vcx));
    assert_eq!(settle(vcx, &log), ["blur site/index.html"]);

    // A press that comes while the app is in use takes the focus after.
    vcx.update(|_, _| page.press());
    vcx.run_until_parked();
    assert!(page_focused(vcx));
}

/// A page that is covered or scrolled out gives the focus back: the keys are for what
/// covers it.
#[gpui::test]
fn a_hidden_page_keeps_no_focus(cx: &mut TestAppContext) {
    let page = Rc::new(Page::default());
    let (host, vcx, log) = open_page(cx, false, page.clone());
    settle(vcx, &log);
    for hide in [
        |h: &mut Host| h.cover = Cover::Menu,
        |h: &mut Host| h.top = 400.,
        |h: &mut Host| h.open = false,
    ] {
        page.press();
        vcx.run_until_parked();
        assert!(page_focused(vcx));
        host.update(vcx, |h, cx| {
            hide(h);
            cx.notify();
        });
        settle(vcx, &log);
        assert!(!page_focused(vcx));
        host.update(vcx, |h, cx| {
            (h.cover, h.top, h.open) = (Cover::None, 50., true);
            cx.notify();
        });
        settle(vcx, &log);
    }
}

/// Copy and Select All, which the app has actions for, act in the page.
#[gpui::test]
fn the_edit_actions_are_the_pages(cx: &mut TestAppContext) {
    use gpui_kit::component::input::{Copy, SelectAll};
    let page = Rc::new(Page::default());
    let (_host, vcx, log) = open_page(cx, false, page.clone());
    settle(vcx, &log);
    vcx.dispatch_action(Copy);
    assert_eq!(settle(vcx, &log), Vec::<String>::new());
    page.press();
    vcx.run_until_parked();
    vcx.dispatch_action(Copy);
    vcx.dispatch_action(SelectAll);
    assert_eq!(settle(vcx, &log), ["edit Copy", "edit SelectAll"]);
}
