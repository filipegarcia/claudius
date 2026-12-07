//! The announcer on GPUI's fake clock, against `ChatSurface.tsx` ~1924-1931:
//! cleared at once, the message 100 ms later, cleared 5 s after that; a new
//! announcement replaces a pending one; the same message twice is read
//! twice (cleared, then set again). Read through the probe: a `Status` node,
//! live, the message as its value.

use std::time::Duration;

use claudius_a11y::announce::{CLEAR_AFTER, SETTLE};
use claudius_a11y::{Announcer, Live, Politeness, Role, probe};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, div,
};

struct Host {
    announcer: Entity<Announcer>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.announcer.clone())
    }
}

struct Ui<'a> {
    announcer: Entity<Announcer>,
    cx: &'a mut VisualTestContext,
}

fn open(cx: &mut TestAppContext, politeness: Politeness) -> Ui<'_> {
    probe::enable();
    let announcer = cx.new(|_| Announcer::new("chat-live-announcer", politeness));
    let (_, cx) = cx.add_window_view({
        let announcer = announcer.clone();
        move |_, _| Host { announcer }
    });
    let mut ui = Ui { announcer, cx };
    ui.draw();
    ui
}

impl Ui<'_> {
    fn draw(&mut self) {
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn announce(&mut self, message: &'static str) {
        self.announcer
            .update(self.cx, |a, cx| a.announce(message, cx));
        self.draw();
    }

    fn wait(&mut self, d: Duration) {
        self.cx.executor().advance_clock(d);
        self.draw();
    }

    /// The node's value, checking it is still the live status node.
    fn value(&mut self, live: Live) -> Option<String> {
        let n = self
            .cx
            .update(|window, _| probe::find(window, "chat-live-announcer"))
            .expect("the announcer is drawn");
        assert_eq!(n.role(), Some(Role::Status));
        assert_eq!(n.live(), Some(live));
        assert!(n.in_tree());
        let model = self
            .announcer
            .read_with(self.cx, |a, _| a.message().to_owned());
        assert_eq!(n.value().unwrap_or_default(), model);
        n.value().map(str::to_owned)
    }
}

const MS: Duration = Duration::from_millis(1);

#[gpui::test]
fn it_sets_the_message_after_100_ms_and_clears_it_5_s_later(cx: &mut TestAppContext) {
    let mut ui = open(cx, Politeness::Polite);
    assert_eq!(ui.value(Live::Polite), None, "empty: no value");

    ui.announce("Message queued.");
    assert_eq!(ui.value(Live::Polite), None);
    ui.wait(SETTLE - MS);
    assert_eq!(ui.value(Live::Polite), None);
    ui.wait(MS);
    assert_eq!(ui.value(Live::Polite).as_deref(), Some("Message queued."));
    ui.wait(CLEAR_AFTER - MS);
    assert_eq!(ui.value(Live::Polite).as_deref(), Some("Message queued."));
    ui.wait(MS);
    assert_eq!(ui.value(Live::Polite), None);
    // Nothing else is pending.
    ui.wait(Duration::from_secs(60));
    assert_eq!(ui.value(Live::Polite), None);
}

#[gpui::test]
fn the_timings_are_the_tss(_: &mut TestAppContext) {
    assert_eq!(SETTLE, Duration::from_millis(100));
    assert_eq!(CLEAR_AFTER, Duration::from_millis(5000));
}

#[gpui::test]
fn the_same_message_again_is_cleared_and_set_again(cx: &mut TestAppContext) {
    let mut ui = open(cx, Politeness::Polite);
    ui.announce("Message queued.");
    ui.wait(SETTLE);
    assert_eq!(ui.value(Live::Polite).as_deref(), Some("Message queued."));

    ui.wait(Duration::from_secs(2));
    ui.announce("Message queued.");
    // Cleared at once, so the screen reader hears a change.
    assert_eq!(ui.value(Live::Polite), None);
    ui.wait(SETTLE);
    assert_eq!(ui.value(Live::Polite).as_deref(), Some("Message queued."));
    // The first one's clear (due 3 s from here) was cancelled: the second
    // stays its full 5 s.
    ui.wait(CLEAR_AFTER - MS);
    assert_eq!(ui.value(Live::Polite).as_deref(), Some("Message queued."));
    ui.wait(MS);
    assert_eq!(ui.value(Live::Polite), None);
}

#[gpui::test]
fn a_new_message_replaces_a_pending_one(cx: &mut TestAppContext) {
    let mut ui = open(cx, Politeness::Assertive);
    ui.announce("First");
    ui.wait(Duration::from_millis(50));
    ui.announce("Second");
    // "First" was never set.
    ui.wait(Duration::from_millis(60));
    assert_eq!(ui.value(Live::Assertive), None);
    ui.wait(Duration::from_millis(40));
    assert_eq!(ui.value(Live::Assertive).as_deref(), Some("Second"));
    ui.wait(CLEAR_AFTER);
    assert_eq!(ui.value(Live::Assertive), None);
}

#[gpui::test]
fn a_shown_message_is_replaced_by_the_next(cx: &mut TestAppContext) {
    let mut ui = open(cx, Politeness::Polite);
    ui.announce("Saved");
    ui.wait(SETTLE + Duration::from_secs(1));
    assert_eq!(ui.value(Live::Polite).as_deref(), Some("Saved"));
    ui.announce("Deleted");
    assert_eq!(ui.value(Live::Polite), None);
    ui.wait(SETTLE);
    assert_eq!(ui.value(Live::Polite).as_deref(), Some("Deleted"));
}

#[gpui::test]
fn the_politeness_is_its_live_setting(_: &mut TestAppContext) {
    assert_eq!(Politeness::default(), Politeness::Polite);
    assert_eq!(Politeness::Polite.live(), Live::Polite);
    assert_eq!(Politeness::Assertive.live(), Live::Assertive);
    let a = Announcer::new("x", Politeness::Assertive);
    assert_eq!(a.politeness(), Politeness::Assertive);
    assert_eq!(a.message(), "");
}

#[gpui::test]
fn it_is_visually_hidden(cx: &mut TestAppContext) {
    let mut ui = open(cx, Politeness::Polite);
    ui.announce("Message queued.");
    ui.wait(SETTLE);
    let n = ui
        .cx
        .update(|window, _| probe::find(window, "chat-live-announcer"))
        .unwrap();
    let b = n.bounds.expect("drawn");
    // `sr-only`: 1 px.
    assert_eq!(b.size, gpui::size(gpui::px(1.), gpui::px(1.)));
}
