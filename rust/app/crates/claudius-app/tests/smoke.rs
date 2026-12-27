//! U21c2w2c: `claudius-app --smoke`'s first-frame watch
//! (`claudius_app::smoke::arm`) on GPUI's test platform, where frames come
//! only when the test delivers them (`Window::simulate_next_frame`). The
//! watch reports once: drawn after the second frame request (the first
//! draws and presents), or timed out when no frame came first. Runs on every
//! platform, as CI's Linux and Windows jobs build it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use claudius_app::smoke::{self, Outcome, Smoke};
use gpui::{
    Context, IntoElement, ParentElement as _, Render, Styled as _, VisualTestContext, Window, div,
    px, size,
};

const TIMEOUT: Duration = Duration::from_secs(5);

struct Page;

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child("Claudius")
    }
}

type Seen = Rc<RefCell<Vec<Outcome>>>;

/// A window with the watch armed, and what it reported.
fn armed(cx: &mut VisualTestContext) -> Seen {
    let seen = Seen::default();
    let noted = seen.clone();
    cx.update(|window, cx| {
        smoke::arm(window, cx, Smoke { timeout: TIMEOUT }, move |o, _| {
            noted.borrow_mut().push(o)
        })
    });
    cx.run_until_parked();
    seen
}

/// The platform's next frame request: its next-frame callbacks, then the
/// draw.
fn frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
}

#[test]
fn the_second_frame_request_reports_drawn_once() {
    let mut app = claudius_ui_driver::app();
    let (_, cx) = claudius_ui_driver::open(&mut app, size(px(800.), px(600.)), |_, _| Page);
    let seen = armed(cx);
    assert!(seen.borrow().is_empty(), "nothing before a frame");
    frame(cx);
    assert!(
        seen.borrow().is_empty(),
        "the first request draws and presents; the report waits for the next"
    );
    frame(cx);
    assert_eq!(*seen.borrow(), [Outcome::Drawn]);
    // The timer fires later and reports nothing more; nor do more frames.
    cx.executor().advance_clock(TIMEOUT * 2);
    cx.run_until_parked();
    frame(cx);
    assert_eq!(*seen.borrow(), [Outcome::Drawn]);
}

#[test]
fn no_frame_within_the_timeout_reports_timed_out_once() {
    let mut app = claudius_ui_driver::app();
    let (_, cx) = claudius_ui_driver::open(&mut app, size(px(800.), px(600.)), |_, _| Page);
    let seen = armed(cx);
    cx.executor()
        .advance_clock(TIMEOUT - Duration::from_millis(1));
    cx.run_until_parked();
    assert!(seen.borrow().is_empty(), "not before the timeout");
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), [Outcome::TimedOut]);
    assert_eq!(Outcome::TimedOut.exit_code(), 1);
    // Frames after it report nothing more.
    frame(cx);
    frame(cx);
    assert_eq!(*seen.borrow(), [Outcome::TimedOut]);
}
