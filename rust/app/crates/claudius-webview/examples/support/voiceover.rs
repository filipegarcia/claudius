//! What VoiceOver is told about a web view in a window with gpui's AccessKit adapter
//! (GF928), asked through the methods AppKit calls for it.

use std::time::Duration;

use accesskit::{
    Action, ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Rect, Role, Tree,
    TreeId, TreeUpdate,
};
use claudius_webview::voiceover;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{MainThreadOnly as _, msg_send};
use objc2_app_kit::{NSApplication, NSView, NSWindow};
use objc2_foundation::{NSArray, NSPoint};
use wry::WebViewExtMacOS as _;

use crate::support;

/// The app's own tree: a window with one button over all of it.
struct App;

impl ActivationHandler for App {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        let all = Rect::new(0., 0., 400., 300.);
        let mut root = Node::new(Role::Window);
        root.set_bounds(all);
        root.set_children([NodeId(1)]);
        let mut button = Node::new(Role::Button);
        button.set_label("the app's");
        button.set_bounds(all);
        button.add_action(Action::Click);
        Some(TreeUpdate {
            nodes: vec![(NodeId(0), root), (NodeId(1), button)],
            tree: Some(Tree::new(NodeId(0))),
            tree_id: TreeId::ROOT,
            focus: NodeId(0),
        })
    }
}

impl ActionHandler for App {
    fn do_action(&mut self, _: ActionRequest) {}
}

fn adapter(window: &NSWindow) -> accesskit_macos::SubclassingAdapter {
    let window = std::ptr::from_ref(window).cast_mut().cast();
    // SAFETY: a live window with a content view.
    unsafe { accesskit_macos::SubclassingAdapter::for_window(window, App, App) }
}

fn is(a: &AnyObject, b: &AnyObject) -> bool {
    std::ptr::eq(a, b)
}

/// Whether `page` is among the children of its window's content view, and how many there
/// are beside it.
fn listed(content: &NSView, page: &NSView) -> (bool, usize) {
    let all: Option<Retained<NSArray>> = unsafe { msg_send![content, accessibilityChildren] };
    let all = all.expect("children");
    let pages = all.iter().filter(|o| is(o, page)).count();
    assert!(pages <= 1, "the page is listed once");
    (pages == 1, all.len() - pages)
}

/// The class of what is under a point of the window.
fn under(window: &NSWindow, x: f64, y: f64) -> String {
    let at = window.convertPointToScreen(NSPoint::new(x, y));
    let content = window.contentView().unwrap();
    let hit: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*content, accessibilityHitTest: at] };
    hit.map_or("nothing".into(), |o| class(&o))
}

fn class(o: &AnyObject) -> String {
    o.class().name().to_string_lossy().into_owned()
}

/// A web view over the left half of a hidden window, in a view of the content view's own,
/// as gpui's is.
fn half(app: &NSApplication) -> (Retained<NSWindow>, wry::WebView) {
    let (window, parent) = support::hidden_window(app, NSPoint::new(0., 0.));
    let webview = wry::WebViewBuilder::new()
        .with_incognito(true)
        .with_bounds(wry::Rect {
            position: wry::dpi::LogicalPosition::new(0., 0.).into(),
            size: wry::dpi::LogicalSize::new(200., 300.).into(),
        })
        .with_html("<button>the page's</button>")
        .build_as_child(&parent)
        .expect("a web view");
    let content = window.contentView().unwrap();
    let inner = NSView::initWithFrame(NSView::alloc(app.mtm()), content.bounds());
    content.addSubview(&inner);
    inner.addSubview(&webview.webview());
    (window, webview)
}

/// Panics when VoiceOver would miss the page, or the app's own elements beside it.
pub fn check(app: &NSApplication) {
    let (window, webview) = half(app);
    let content = window.contentView().unwrap();
    let page: Retained<NSView> = Retained::into_super(Retained::into_super(webview.webview()));

    // With no adapter AppKit answers, and there is nothing to change.
    voiceover::include_pages(&webview);
    let first = adapter(&window);
    autoreleasepool(|_| {
        // What GF928 is about: with the adapter alone the page is in neither answer.
        assert_eq!(listed(&content, &page), (false, 1));
        let own = under(&window, 300., 150.);
        assert!(own.starts_with("AccessKit"), "{own}");
        assert_eq!(under(&window, 100., 150.), own);

        voiceover::include_pages(&webview);
        voiceover::include_pages(&webview);
        assert_eq!(listed(&content, &page), (true, 1));
        assert_eq!(under(&window, 300., 150.), own, "beside the page");
        assert_ne!(under(&window, 100., 150.), own, "in the page");

        // The page is a part of the window.
        let parent: Option<Retained<AnyObject>> = unsafe { msg_send![&*page, accessibilityParent] };
        let parent = parent.expect("a parent");
        assert!(is(&parent, &window) || is(&parent, &content), "{parent:?}");

        // Once the page has loaded, WebKit's element for what is in it is what is found
        // there, and what has the keyboard when the page does.
        let inside = || -> Option<Retained<AnyObject>> {
            let all: Option<Retained<NSArray>> =
                unsafe { msg_send![&*page, accessibilityChildren] };
            all.and_then(|all| all.firstObject())
        };
        let loaded = support::pump_until(app, Duration::from_secs(20), || inside().is_some());
        assert!(loaded, "WebKit has an element for the page");
        let inside = inside().unwrap();
        println!(
            "VoiceOver finds {} in a page, {own} beside it",
            class(&inside)
        );
        assert_eq!(under(&window, 100., 150.), class(&inside));
        webview.focus().unwrap();
        let focus: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*window, accessibilityFocusedUIElement] };
        assert_eq!(focus.map(|f| class(&f)), Some(class(&inside)));

        // A preview scrolled out of view is hidden.
        webview.set_visible(false).unwrap();
        assert_eq!(listed(&content, &page), (false, 1));
        assert_eq!(under(&window, 100., 150.), own);
        webview.set_visible(true).unwrap();
        assert_eq!(listed(&content, &page), (true, 1));
    });

    // A second window shares AccessKit's class, and has its own page only.
    let (other, second) = half(app);
    let other_page: Retained<NSView> = Retained::into_super(Retained::into_super(second.webview()));
    let other_content = other.contentView().unwrap();
    let other_adapter = adapter(&other);
    voiceover::include_pages(&second);
    autoreleasepool(|_| {
        assert_eq!(listed(&other_content, &other_page), (true, 1));
        assert!(!listed(&other_content, &page).0);
        assert_eq!(listed(&content, &page), (true, 1));
    });

    // A window that closes takes its adapter away first.
    drop(first);
    autoreleasepool(|_| {
        let _ = under(&window, 100., 150.);
        let _: Option<Retained<NSArray>> = unsafe { msg_send![&*content, accessibilityChildren] };
        assert_eq!(listed(&other_content, &other_page), (true, 1));
    });
    drop(other_adapter);
}
