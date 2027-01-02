//! GF538: the app's notice in the in-app browser. The page is a native view
//! over all its window draws, so the notice gets a strip of its own.

use claudius_webview::browser::{BrowserView, WindowNotice};
use gpui::{
    App, InteractiveElement as _, IntoElement as _, Styled as _, TestAppContext, VisualTestContext,
    div, px, size,
};

struct Shown(bool);

impl gpui::Global for Shown {}

fn notice(cx: &App) -> Option<gpui::AnyElement> {
    cx.global::<Shown>().0.then(|| {
        div()
            .debug_selector(|| "notice".into())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element()
    })
}

#[gpui::test]
fn the_page_makes_room_for_the_notice(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Shown(false));
        cx.set_global(WindowNotice(notice));
    });
    let window = cx.add_window(|_, cx| BrowserView::blank(cx));
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.simulate_resize(size(px(1100.), px(800.)));
    let mut show = |on: bool| {
        cx.update(|window, cx| {
            cx.set_global(Shown(on));
            window.refresh();
            window.draw(cx).clear(cx);
        });
        (
            cx.debug_bounds("browser-page").unwrap(),
            cx.debug_bounds("notice"),
        )
    };
    let (whole, none) = show(false);
    assert_eq!((whole.size, none), (size(px(1100.), px(800.)), None));
    let (page, notice) = show(true);
    let notice = notice.expect("the notice");
    assert_eq!(page.origin, whole.origin, "the page stays in its place");
    assert!(
        notice.top() >= page.bottom(),
        "the page covers nothing of it"
    );
    assert_eq!(notice.bottom(), px(800.));
    assert_eq!(show(false).0, whole);
}
