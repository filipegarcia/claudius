//! GF848: the in-app browser's page has the keyboard without a press in it.

use std::cell::Cell;
use std::rc::Rc;

use claudius_webview::browser::BrowserView;
use gpui::{TestAppContext, VisualTestContext};

#[gpui::test]
fn the_page_has_the_keyboard_from_the_start_and_when_it_is_back(cx: &mut TestAppContext) {
    let taken = Rc::new(Cell::new(0));
    let count = taken.clone();
    let window = cx.add_window(move |window, cx| {
        let take = Rc::new(move || count.set(count.get() + 1));
        BrowserView::blank_with_keyboard(take, window, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    assert!(taken.get() > 0, "from the start");
    taken.set(0);
    cx.deactivate_window();
    assert_eq!(taken.get(), 0, "another window is in front");
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(taken.get(), 1, "back in front");
}
