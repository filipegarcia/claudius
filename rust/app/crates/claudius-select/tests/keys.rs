//! The select in a headless window (`TestAppContext`, CoreText), against
//! Chromium's `<select>` on macOS (see the crate docs): a press, Space,
//! Up / Down, Alt+Down and F4 open it; Up / Down / Home / End move; typing
//! finds; Enter, Space or a click picks; Escape or a press outside closes
//! without picking; Enter on the closed select submits; typing on it picks;
//! focus stays on the trigger; the list scrolls to the active option.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_gpui_theme::ThemeName;
use claudius_select::{Answer, Ids, PageSelect, Spec, sync};
use gpui::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    KeyBinding, Modifiers, ParentElement as _, Render, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState};

gpui::actions!(host, [HostEscape, HostEnter, HostHome, HostPageDown]);

const EVENTS: [&str; 30] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "PermissionRequest",
    "PermissionDenied",
    "SessionStart",
    "SessionEnd",
    "Setup",
    "Stop",
    "StopFailure",
    "SubagentStart",
    "SubagentStop",
    "PreCompact",
    "PostCompact",
    "Notification",
    "UserPromptSubmit",
    "InstructionsLoaded",
    "ConfigChange",
    "CwdChanged",
    "FileChanged",
    "WorktreeCreate",
    "WorktreeRemove",
    "TaskCreated",
    "TaskCompleted",
    "TeammateIdle",
    "Elicitation",
    "ElicitationResult",
    "MessageQueued",
    "SessionIdle",
];

const TYPES: [&str; 4] = ["user", "feedback", "project", "reference"];

/// A page: a field focused first, a long select and a short one, their
/// values and open states in its own model, and what came back.
struct Host {
    event: usize,
    /// How many of [`EVENTS`] the Event select offers.
    events: usize,
    event_open: bool,
    kind: usize,
    kind_open: bool,
    event_select: Option<PageSelect>,
    kind_select: Option<PageSelect>,
    search: Entity<InputState>,
    answers: Vec<(&'static str, Answer)>,
    /// The page's own Escape / Enter / Home that fired.
    host_keys: Vec<&'static str>,
}

impl Host {
    fn apply(&mut self, which: &'static str, a: Answer) {
        self.answers.push((which, a));
        let (value, open) = match which {
            "event" => (&mut self.event, &mut self.event_open),
            _ => (&mut self.kind, &mut self.kind_open),
        };
        match a {
            Answer::Open => *open = true,
            Answer::Close => *open = false,
            Answer::Pick(i) => {
                *value = i;
                *open = false;
            }
            Answer::Submit => {}
        }
    }
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let event = Spec::new(
            Ids::new("event"),
            EVENTS[..self.events].iter().copied(),
            Some(self.event),
        )
        .open(self.event_open);
        let kind = Spec::new(Ids::new("kind").options("kind"), TYPES, Some(self.kind))
            .open(self.kind_open);
        sync(&mut self.event_select, Some(event), cx);
        sync(&mut self.kind_select, Some(kind), cx);
        let e = self.event_select.as_ref().unwrap().render(
            ThemeName::Dark,
            cx,
            |h: &mut Host, a, _, cx| {
                h.apply("event", a);
                cx.notify();
            },
        );
        let k = self.kind_select.as_ref().unwrap().render(
            ThemeName::Dark,
            cx,
            |h: &mut Host, a, _, cx| {
                h.apply("kind", a);
                cx.notify();
            },
        );
        div()
            .key_context("Host")
            .on_action(cx.listener(|h, _: &HostEscape, _, _| h.host_keys.push("escape")))
            .on_action(cx.listener(|h, _: &HostEnter, _, _| h.host_keys.push("enter")))
            .on_action(cx.listener(|h, _: &HostHome, _, _| h.host_keys.push("home")))
            .on_action(cx.listener(|h, _: &HostPageDown, _, _| h.host_keys.push("pagedown")))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(16.))
            .child(
                div()
                    .debug_selector(|| "title".into())
                    .h(px(20.))
                    .child("Add hook"),
            )
            .child(div().w(px(300.)).child(Input::new(&self.search)))
            // Side by side, as the Hooks form's: the one's list doesn't
            // cover the other.
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(div().w(px(240.)).child(e))
                    .child(div().w(px(240.)).child(k)),
            )
    }
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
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
        cx.bind_keys([
            KeyBinding::new("escape", HostEscape, Some("Host")),
            KeyBinding::new("enter", HostEnter, Some("Host")),
            KeyBinding::new("home", HostHome, Some("Host")),
            KeyBinding::new("pagedown", HostPageDown, Some("Host")),
        ]);
    });
    cx
}

fn open(app: &mut TestAppContext) -> Ui {
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Host {
                    event: 1,
                    events: EVENTS.len(),
                    event_open: false,
                    kind: 0,
                    kind_open: false,
                    event_select: None,
                    kind_select: None,
                    search: cx.new(|cx| InputState::new(window, cx)),
                    answers: Vec::new(),
                    host_keys: Vec::new(),
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(900.), px(700.)));
    let mut ui = Ui { host, cx };
    ui.settle();
    ui
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// Past the type-ahead session.
    fn pause(&mut self) {
        self.cx
            .executor()
            .advance_clock(Duration::from_millis(1100));
        self.settle();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} not drawn"))
    }

    fn click(&mut self, selector: &str) {
        let b = self.bounds(selector);
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn hover(&mut self, selector: &str) {
        let b = self.bounds(selector);
        self.cx
            .simulate_mouse_move(b.center(), None, Modifiers::none());
        self.settle();
    }

    fn read<T>(&mut self, f: impl FnOnce(&Host) -> T) -> T {
        self.host.read_with(&self.cx, |h, _| f(h))
    }

    fn answers(&mut self) -> Vec<(&'static str, Answer)> {
        self.read(|h| h.answers.clone())
    }

    fn last(&mut self) -> Option<(&'static str, Answer)> {
        self.answers().last().copied()
    }

    fn active(&mut self) -> usize {
        self.read(|h| h.event_select.as_ref().unwrap().active())
    }

    /// Which control has focus.
    fn focus(&mut self) -> &'static str {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            let h = host.read(cx);
            if h.search.read(cx).focus_handle(cx).is_focused(window) {
                "search"
            } else if h.event_select.as_ref().unwrap().is_focused(window) {
                "event"
            } else if h.kind_select.as_ref().unwrap().is_focused(window) {
                "kind"
            } else {
                "none"
            }
        })
    }

    fn focus_event(&mut self) {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            let f = host
                .read(cx)
                .event_select
                .as_ref()
                .unwrap()
                .focus_handle()
                .clone();
            window.focus(&f, cx);
        });
        self.settle();
    }

    fn is_open(&mut self) -> bool {
        self.read(|h| h.event_open)
    }
}

#[test]
fn a_press_opens_on_the_selected_option_and_a_click_picks() {
    let mut app = app();
    let mut ui = open(&mut app);
    assert!(ui.drawn("event"));
    assert!(!ui.drawn("event-list"));
    ui.click("event");
    assert_eq!(ui.last(), Some(("event", Answer::Open)));
    assert!(ui.drawn("event-list"));
    assert_eq!(ui.focus(), "event", "the press focused the trigger");
    assert_eq!(ui.active(), 1, "on the selected option");
    ui.click("event-option-Stop");
    assert_eq!(ui.last(), Some(("event", Answer::Pick(9))));
    assert!(!ui.drawn("event-list"));
    assert_eq!(ui.read(|h| h.event), 9);
    assert_eq!(ui.focus(), "event");
    // Picking the selected one again is no change.
    ui.click("event");
    ui.click("event-option-Stop");
    assert_eq!(ui.last(), Some(("event", Answer::Close)));
    assert!(!ui.is_open());
}

#[test]
fn the_trigger_again_or_a_press_outside_closes_without_picking() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("event");
    ui.click("event");
    assert_eq!(
        ui.answers(),
        vec![("event", Answer::Open), ("event", Answer::Close)]
    );
    assert!(!ui.drawn("event-list"));
    ui.click("event");
    ui.click("title");
    assert_eq!(ui.last(), Some(("event", Answer::Close)));
    assert!(!ui.drawn("event-list"));
    assert_eq!(ui.read(|h| h.event), 1, "nothing picked");
    // The next press opens it.
    ui.click("event");
    assert!(ui.drawn("event-list"));
    // A press on the other select closes this one and opens that one.
    ui.click("kind");
    assert!(!ui.read(|h| h.event_open));
    assert!(ui.read(|h| h.kind_open));
    assert_eq!(ui.focus(), "kind");
}

#[test]
fn space_up_down_alt_down_and_f4_open_it_from_the_keyboard() {
    for key in ["space", "up", "down", "alt-down", "alt-up", "f4"] {
        let mut app = app();
        let mut ui = open(&mut app);
        ui.focus_event();
        ui.keys(key);
        assert_eq!(ui.answers(), vec![("event", Answer::Open)], "{key}");
        assert!(ui.drawn("event-list"), "{key}");
        assert_eq!(ui.active(), 1, "{key}: on the selected option");
        assert_eq!(ui.read(|h| h.event), 1, "{key} didn't change it");
    }
}

#[test]
fn enter_on_the_closed_select_submits_and_home_goes_to_the_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    ui.keys("enter");
    assert_eq!(ui.answers(), vec![("event", Answer::Submit)]);
    assert!(!ui.drawn("event-list"));
    ui.keys("home");
    ui.keys("escape");
    assert_eq!(ui.read(|h| h.host_keys.clone()), vec!["home", "escape"]);
    assert_eq!(ui.answers().len(), 1);
}

#[test]
fn arrows_home_and_end_move_and_enter_picks() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    ui.keys("space");
    ui.keys("down down");
    assert_eq!(ui.active(), 3);
    ui.keys("up");
    assert_eq!(ui.active(), 2);
    ui.keys("end");
    assert_eq!(ui.active(), EVENTS.len() - 1);
    ui.keys("down");
    assert_eq!(ui.active(), EVENTS.len() - 1);
    ui.keys("home");
    assert_eq!(ui.active(), 0);
    ui.keys("up down down down");
    assert_eq!(ui.active(), 3);
    assert_eq!(ui.read(|h| h.event), 1, "moving doesn't pick");
    ui.keys("enter");
    assert_eq!(ui.last(), Some(("event", Answer::Pick(3))));
    assert!(!ui.drawn("event-list"));
    assert_eq!(ui.read(|h| h.event), 3);
    assert_eq!(ui.focus(), "event");
    assert!(
        ui.read(|h| h.host_keys.is_empty()),
        "the page's keys didn't fire"
    );
    // The trigger shows the pick.
    assert_eq!(
        ui.read(|h| h.event_select.as_ref().unwrap().spec().text().to_string()),
        "PostToolBatch"
    );
}

/// U37c: the popup's list box pages by what it shows less one (Blink's
/// `NextSelectableOptionPageAway`), stopping at the ends; on the closed
/// select the keys are the page's, as Home and End are on macOS.
#[test]
fn page_up_and_page_down_move_a_page_and_on_the_closed_select_go_to_the_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    ui.keys("pagedown");
    assert!(!ui.is_open());
    assert!(ui.answers().is_empty());
    assert_eq!(ui.read(|h| h.host_keys.clone()), vec!["pagedown"]);
    ui.keys("space");
    let list = ui.bounds("event-list");
    let row = ui.bounds("event-option-PreToolUse").size.height;
    let shown = ((list.size.height - px(10.) + px(0.5)) / row).floor() as usize;
    let page = shown - 1;
    assert!((8..=20).contains(&page), "a page of {page}");
    ui.keys("pagedown");
    assert_eq!(ui.active(), 1 + page);
    ui.keys("pagedown pagedown pagedown");
    assert_eq!(ui.active(), EVENTS.len() - 1, "stops at the last");
    ui.keys("pageup");
    assert_eq!(ui.active(), EVENTS.len() - 1 - page);
    ui.keys("pageup pageup pageup");
    assert_eq!(ui.active(), 0, "stops at the first");
    assert_eq!(ui.read(|h| h.event), 1, "paging doesn't pick");
    assert_eq!(
        ui.read(|h| h.host_keys.len()),
        1,
        "the page's PageDown didn't fire while open"
    );
    ui.keys("pagedown enter");
    assert_eq!(ui.last(), Some(("event", Answer::Pick(page))));
}

#[test]
fn escape_closes_without_picking_and_keeps_the_focus() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    ui.keys("down");
    ui.keys("down down");
    ui.keys("escape");
    assert_eq!(ui.last(), Some(("event", Answer::Close)));
    assert!(!ui.drawn("event-list"));
    assert_eq!(ui.read(|h| h.event), 1);
    assert_eq!(ui.focus(), "event");
    assert!(
        ui.read(|h| h.host_keys.is_empty()),
        "the page's Escape didn't fire"
    );
    // Opening again starts on the selected option, not where it was left.
    ui.keys("space");
    assert_eq!(ui.active(), 1);
}

#[test]
fn space_picks_and_tab_closes_and_goes_on() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    ui.keys("space down space");
    assert_eq!(ui.last(), Some(("event", Answer::Pick(2))));
    ui.keys("space");
    assert!(ui.is_open());
    ui.keys("tab");
    assert_eq!(ui.last(), Some(("event", Answer::Close)));
    assert!(!ui.is_open());
    assert_eq!(ui.read(|h| h.event), 2);
}

#[test]
fn typing_in_the_open_list_moves_and_on_the_closed_select_picks() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    ui.keys("space");
    ui.keys("s");
    assert_eq!(ui.active(), 6, "SessionStart");
    ui.keys("u");
    assert_eq!(ui.active(), 11, "SubagentStart");
    ui.pause();
    ui.keys("s");
    assert_eq!(ui.active(), 12, "SubagentStop: the next 's'");
    ui.keys("s");
    assert_eq!(ui.active(), 29, "SessionIdle: 's' again cycles");
    assert!(ui.is_open(), "typing doesn't pick");
    assert_eq!(ui.read(|h| h.event), 1);
    ui.keys("escape");
    ui.pause();
    // Closed: typing picks.
    ui.keys("n");
    assert_eq!(ui.last(), Some(("event", Answer::Pick(15))));
    assert_eq!(ui.read(|h| h.event), 15);
    assert!(!ui.is_open());
    // Upper case and the page's modifiers: Command-letters aren't typed
    // (macOS gives them a character too).
    ui.pause();
    ui.keys("cmd-p->p");
    assert_eq!(ui.read(|h| h.event), 15);
    ui.keys("P");
    assert_eq!(
        ui.read(|h| h.event),
        0,
        "PreToolUse: the first 'p' after 15"
    );
}

#[test]
fn space_within_a_type_ahead_session_is_typed() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    // "s" picks SessionStart on the closed select; Space right after it
    // is a typed space ("s " matches nothing), so the list stays shut.
    ui.keys("s");
    assert_eq!(ui.read(|h| h.event), 6);
    ui.keys("space");
    assert!(!ui.is_open());
    ui.pause();
    ui.keys("space");
    assert!(ui.is_open());
    // Tab's "\t" isn't typed: Space after it still opens.
    ui.keys("escape");
    ui.pause();
    ui.keys("tab");
    ui.focus_event();
    ui.keys("space");
    assert!(ui.is_open());
}

#[test]
fn the_mouse_over_an_option_makes_it_active() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("event");
    ui.hover("event-option-PostToolBatch");
    assert_eq!(ui.active(), 3);
    ui.keys("down");
    assert_eq!(ui.active(), 4);
    ui.keys("enter");
    assert_eq!(ui.read(|h| h.event), 4);
}

#[test]
fn the_list_scrolls_to_keep_the_active_option_in_view() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    ui.keys("space");
    let list = ui.bounds("event-list");
    let visible = |ui: &mut Ui, label: &str| {
        let b = ui.bounds(&format!("event-option-{label}"));
        b.top() >= list.top() && b.bottom() <= list.bottom() + px(0.5)
    };
    assert!(visible(&mut ui, "PostToolUse"));
    assert!(
        !visible(&mut ui, "SessionIdle"),
        "the list is longer than it shows"
    );
    ui.keys("end");
    assert!(visible(&mut ui, "SessionIdle"), "End scrolled to the last");
    assert!(!visible(&mut ui, "PreToolUse"));
    ui.keys("home");
    assert!(visible(&mut ui, "PreToolUse"));
    // Opening on a selected option far down shows it.
    ui.keys("escape");
    ui.host.update(&mut ui.cx, |h, cx| {
        h.event = 25;
        cx.notify();
    });
    ui.settle();
    ui.keys("space");
    assert!(visible(&mut ui, "TeammateIdle"));
}

#[test]
fn fewer_options_while_open_keep_the_active_one_in_range() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    ui.keys("space end");
    assert_eq!(ui.active(), EVENTS.len() - 1);
    ui.host.update(&mut ui.cx, |h, cx| {
        h.events = 10;
        cx.notify();
    });
    ui.settle();
    assert_eq!(ui.active(), 9);
    ui.keys("enter");
    assert_eq!(ui.last(), Some(("event", Answer::Pick(9))));
}

#[test]
fn control_characters_are_not_typed() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.focus_event();
    // An unbound key that carries a control character (DEL): no
    // type-ahead session starts, so Space still opens.
    ui.keys("f6->\u{7f}");
    ui.keys("space");
    assert!(ui.is_open());
}

#[test]
fn the_other_select_has_its_own_ids_and_state() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("kind");
    assert!(ui.drawn("kind-list"));
    assert!(ui.drawn("kind-feedback"));
    ui.keys("down down enter");
    assert_eq!(ui.last(), Some(("kind", Answer::Pick(2))));
    assert_eq!(ui.read(|h| (h.kind, h.event)), (2, 1));
    assert_eq!(ui.focus(), "kind");
    // Dropping a select (its form closed) and showing it again starts
    // fresh.
    let host = ui.host.clone();
    ui.cx.update(|_, cx| {
        host.update(cx, |h, cx| {
            sync(&mut h.kind_select, None, cx);
            assert!(h.kind_select.is_none());
        })
    });
}

#[test]
fn a_page_that_closes_it_itself_is_followed() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("event");
    ui.host.update(&mut ui.cx, |h, cx| {
        h.event_open = false;
        cx.notify();
    });
    ui.settle();
    assert!(!ui.drawn("event-list"));
    // And opens it.
    ui.host.update(&mut ui.cx, |h, cx| {
        h.event = 5;
        h.event_open = true;
        cx.notify();
    });
    ui.settle();
    assert!(ui.drawn("event-list"));
    assert_eq!(ui.active(), 5);
    assert_eq!(ui.answers(), vec![("event", Answer::Open)]);
}
