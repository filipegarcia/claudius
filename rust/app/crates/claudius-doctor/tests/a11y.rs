//! The Doctor page's accessibility (U22i) through claudius-a11y's probe and
//! the keyboard, over the fixture: the roles and names app/doctor/page.tsx
//! gives its controls (Chat and a check's link are `<Link>`s, Re-run and Fix
//! `<button>`s, the sections' `<h2>`s), the Tab order against the DOM's, and
//! Enter / Space pressing the focused control. macOS (the CoreText text
//! system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use claudius_a11y::{Role, probe};
use claudius_doctor::data::DoctorData;
use claudius_doctor::fixture::{self, Answer, Call, DEMO_WS, FixtureDoctorData};
use claudius_doctor::view::{DoctorEvent, DoctorScreen};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, ParentElement as _, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;

/// The page under a focused root, as the shell draws it: gpui-kit's Tab
/// binding needs a focused element above the controls.
struct Host {
    focus: FocusHandle,
    screen: Entity<DoctorScreen>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(self.screen.clone())
    }
}

struct Ui {
    screen: Entity<DoctorScreen>,
    data: FixtureDoctorData,
    events: Arc<Mutex<Vec<DoctorEvent>>>,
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
    });
    cx
}

fn open(app: &mut TestAppContext, data: FixtureDoctorData) -> Ui {
    probe::enable();
    let doctor: Arc<dyn DoctorData> = Arc::new(data.clone());
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| Host {
                    focus: cx.focus_handle(),
                    screen: cx.new(|cx| DoctorScreen::new(doctor, cx)),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1200.), px(2400.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let screen = cx.update(|window, cx| {
        let (focus, screen) = {
            let h = host.read(cx);
            (h.focus.clone(), h.screen.clone())
        };
        window.focus(&focus, cx);
        cx.subscribe(&screen, move |_, ev: &DoctorEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(None), ThemeName::Dark, cx));
        screen
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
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

    fn tab(&mut self, times: usize) {
        for _ in 0..times {
            self.cx.simulate_keystrokes("tab");
            self.settle();
        }
    }

    /// A key's press and release (GPUI clicks on the release).
    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    fn events(&self) -> Vec<DoctorEvent> {
        self.events.lock().unwrap().clone()
    }
}

/// A control the keyboard reaches: its role and name, a tab stop, clickable.
#[track_caller]
fn control(n: &probe::Snapshot, role: Role, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(role), Some(name)));
    assert!(n.in_tree() && n.focusable() && n.clickable(), "{name}");
    assert!(!n.disabled(), "{name}");
}

#[track_caller]
fn heading(n: &probe::Snapshot, level: usize, name: &str) {
    assert_eq!((n.role(), n.name()), (Some(Role::Heading), Some(name)));
    assert_eq!(n.node().level(), Some(level), "{name}");
    assert!(n.in_tree() && !n.focusable() && !n.clickable(), "{name}");
}

#[test]
fn the_header_is_a_link_a_heading_and_a_button() {
    let mut app = app();
    let data = FixtureDoctorData::demo();
    data.set_report(Answer::Pending);
    let mut ui = open(&mut app, data);
    control(&ui.find("doctor-back"), Role::Link, "Chat");
    heading(&ui.find("doctor-title"), 1, "Doctor");
    control(&ui.find("doctor-rerun"), Role::Button, "Re-run");
    assert_eq!(ui.find("doctor-rerun").description(), None);
}

#[test]
fn the_sections_are_level_two_headings_and_the_rows_actions_are_named() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::demo());
    heading(&ui.find("doctor-checks-heading"), 2, "Checks");
    heading(
        &ui.find("doctor-api-connectivity-heading"),
        2,
        "API connectivity",
    );
    heading(&ui.find("doctor-config-files-heading"), 2, "Config files");
    heading(&ui.find("doctor-prompt-audit-heading"), 2, "Prompt audit");
    let fix = ui.find("doctor-fix-projects-dir");
    control(&fix, Role::Button, "Fix");
    assert_eq!(
        fix.description(),
        Some("Create the missing directory for \"~/.claude/projects\"")
    );
    for (id, name) in [
        (format!("claude-md-size:{DEMO_WS}"), "Review in Memory"),
        (format!("prompt-audit:{DEMO_WS}"), "Review in Memory"),
        (
            format!("telemetry-env:{DEMO_WS}"),
            "Open Settings \u{2192} Environment",
        ),
    ] {
        let link = ui.find(&format!("doctor-link-{id}"));
        control(&link, Role::Link, name);
        assert_eq!(link.description(), None);
    }
}

#[test]
fn a_fix_in_flight_is_a_disabled_button_out_of_the_tab_order() {
    let mut app = app();
    let data = FixtureDoctorData::new(fixture::failures());
    data.set_fix(Some(Answer::Pending));
    let mut ui = open(&mut app, data);
    // Chat, Re-run, then the first row's Fix.
    ui.tab(3);
    ui.press("enter");
    assert_eq!(
        ui.data.calls(),
        [
            Call::Report,
            Call::Connectivity,
            Call::Fix("claude-dir".into())
        ]
    );
    let busy = ui.find("doctor-fix-claude-dir");
    assert_eq!(
        (busy.role(), busy.name()),
        (Some(Role::Button), Some("Fixing\u{2026}"))
    );
    assert!(busy.disabled() && !busy.focusable());
    assert_eq!(
        busy.description(),
        Some("Create the missing directory for \"~/.claude\"")
    );
    // The other row's stays a control.
    control(&ui.find("doctor-fix-projects-dir"), Role::Button, "Fix");
}

// ---- T07b2d6a: a disabled control's place ------------------------------------

impl Ui {
    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// The focus a middle-button press on `selector` leaves: GPUI focuses a
    /// focusable element on any button's press, and only a left press
    /// clicks.
    fn press_focus(&mut self, selector: &'static str) -> Option<FocusHandle> {
        let at = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
            .center();
        let none = gpui::Modifiers::none();
        self.cx
            .simulate_mouse_down(at, gpui::MouseButton::Middle, none);
        self.cx
            .simulate_mouse_up(at, gpui::MouseButton::Middle, none);
        self.settle();
        self.focused()
    }

    /// Shift-Tab (what gpui-kit's `Root` binds it to) from `from`.
    fn back_tab_from(&mut self, from: &FocusHandle) -> Option<FocusHandle> {
        self.cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_prev(cx);
        });
        self.settle();
        self.focused()
    }
}

/// `<button disabled={fixingId === c.id}>` (page.tsx:322) is no Tab stop
/// while its fix runs (T07b2d6a): Shift-Tab from the next row's Fix passes
/// it by. Pressed from the keyboard, it keeps its place: the focus stays
/// on it and Tab goes on to the next Fix, as from Chromium's starting
/// point (a focus no frame paints never reaches `Root`'s Tab binding).
/// Once the fix settles it is a stop again.
#[test]
fn a_disabled_fix_leaves_the_tab_order_and_keeps_its_place() {
    let mut app = app();
    let data = FixtureDoctorData::new(fixture::failures());
    data.set_fix(Some(Answer::Pending));
    let mut ui = open(&mut app, data);
    let fix = ui
        .press_focus("doctor-fix-claude-dir")
        .expect("Fix is focusable");
    let next = ui
        .press_focus("doctor-fix-projects-dir")
        .expect("the next Fix is focusable");
    assert_ne!(fix, next);
    assert_eq!(ui.back_tab_from(&next), Some(fix.clone()));

    // Shift-Tab put the focus on it: Enter starts its fix.
    ui.press("enter");
    assert_eq!(ui.data.count(|c| matches!(c, Call::Fix(_))), 1);
    let busy = ui.find("doctor-fix-claude-dir");
    assert_eq!(
        (busy.role(), busy.name()),
        (Some(Role::Button), Some("Fixing\u{2026}"))
    );
    assert!(busy.disabled() && !busy.focusable() && !busy.clickable());
    assert_eq!(ui.focused(), Some(fix.clone()), "its place kept");
    ui.press("enter");
    assert_eq!(ui.data.count(|c| matches!(c, Call::Fix(_))), 1);
    ui.tab(1);
    assert_eq!(ui.focused(), Some(next.clone()), "Tab goes on after it");
    let before = ui.back_tab_from(&next);
    assert!(
        before.is_some() && before != Some(fix.clone()),
        "Shift-Tab skips the disabled Fix"
    );

    // `finally { setFixingId(null) }`: a stop again.
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.fixing_id = None;
                    Vec::new()
                },
                cx,
            )
        })
    });
    ui.settle();
    assert!(!ui.find("doctor-fix-claude-dir").disabled());
    assert_eq!(ui.back_tab_from(&next), Some(fix));
}

/// What the `n`th Tab stop does when `key` presses it, on the warnings
/// report.
fn nth_stop(n: usize, key: &'static str) -> (Vec<DoctorEvent>, Vec<Call>) {
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::demo());
    ui.tab(n);
    ui.press(key);
    (ui.events(), ui.data.calls())
}

#[test]
fn tab_visits_the_controls_in_the_dom_s_order_and_enter_or_space_presses() {
    let nav = |href: String| {
        (
            vec![DoctorEvent::Navigate(href)],
            vec![Call::Report, Call::Connectivity],
        )
    };
    for key in ["enter", "space"] {
        // No stop yet: the key presses nothing.
        assert_eq!(
            nth_stop(0, key),
            (vec![], vec![Call::Report, Call::Connectivity]),
            "{key}"
        );
        // page.tsx:111 Chat, :120 Re-run.
        assert_eq!(nth_stop(1, key), nav("/".into()), "{key}");
        assert_eq!(
            nth_stop(2, key),
            (
                vec![],
                vec![
                    Call::Report,
                    Call::Connectivity,
                    Call::Report,
                    Call::Connectivity,
                ]
            ),
            "{key}"
        );
        // "Checks", row by row: the Fix, then the two links.
        assert_eq!(
            nth_stop(3, key),
            (
                vec![],
                vec![
                    Call::Report,
                    Call::Connectivity,
                    Call::Fix("projects-dir".into()),
                    Call::Report,
                    Call::Connectivity,
                ]
            ),
            "{key}"
        );
        assert_eq!(nth_stop(4, key), nav(format!("/{DEMO_WS}/memory")), "{key}");
        assert_eq!(nth_stop(5, key), nav("/settings".into()), "{key}");
        // "Prompt audit".
        assert_eq!(nth_stop(6, key), nav(format!("/{DEMO_WS}/memory")), "{key}");
        // Past the last one, Tab is back on Chat.
        assert_eq!(nth_stop(7, key), nav("/".into()), "{key}");
    }
}

// ---- U22k2a: the page's scroll area follows Tab's focus ---------------------

/// page.tsx's `overflow-auto` body: the "Prompt audit" row's link, the
/// last stop and below the fold, comes into view by its end when Tab
/// reaches it (the sixth Tab), and not before.
#[test]
fn tab_scrolls_the_focused_control_into_the_page() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::demo());
    ui.cx.simulate_resize(size(px(1200.), px(250.)));
    ui.settle();
    let area = ui.find("doctor-scroll").bounds.unwrap();
    // The lowest link drawn.
    let id = ui
        .cx
        .update(|window, _| probe::all(window))
        .iter()
        .filter(|s| {
            s.path
                .last()
                .is_some_and(|id| id.starts_with("doctor-link-"))
        })
        .max_by(|a, b| {
            let top = |s: &probe::Snapshot| f32::from(s.bounds.unwrap().top());
            top(a).total_cmp(&top(b))
        })
        .and_then(|s| s.path.last().cloned())
        .expect("a link");
    let link = |ui: &mut Ui| ui.find(&id).bounds.unwrap();
    assert!(link(&mut ui).top() > area.bottom(), "below the fold");
    let mut steps = 0;
    while link(&mut ui).bottom() != area.bottom() {
        assert!(link(&mut ui).bottom() > area.bottom(), "step {steps}");
        assert!(steps < 6, "the link never came into view");
        ui.press("tab");
        steps += 1;
    }
    assert_eq!(steps, 6, "shown when Tab reached it");
    ui.press("enter");
    assert_eq!(
        ui.events(),
        vec![DoctorEvent::Navigate(format!("/{DEMO_WS}/memory"))]
    );
}

#[test]
fn only_overflowing_reports_without_actions_take_tab_and_scroll_by_arrow() {
    let mut app = app();
    let mut ui = open(&mut app, FixtureDoctorData::new(fixture::all_green()));
    assert!(!ui.find("doctor-scroll").focusable());

    ui.cx.simulate_resize(size(px(1200.), px(250.)));
    ui.settle();
    assert!(ui.find("doctor-scroll").focusable());
    let top = |ui: &mut Ui| ui.find("doctor-checks-heading").bounds.unwrap().top();
    let start = top(&mut ui);
    ui.tab(3); // Chat, Re-run, report
    ui.press("down");
    // Past the keyboard scroll's motion (U22k2d1m13).
    ui.cx
        .executor()
        .advance_clock(claudius_a11y::scroller::GLIDE);
    ui.settle();
    assert_eq!(top(&mut ui), start - px(40.));

    ui.data.set_report(Answer::Ready(Ok(fixture::warnings())));
    ui.press("shift-tab"); // Re-run
    ui.press("enter");
    assert!(!ui.find("doctor-scroll").focusable());
}
