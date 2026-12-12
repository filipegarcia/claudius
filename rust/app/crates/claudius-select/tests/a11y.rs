//! The select's accessibility (U22h) through claudius-a11y's probe: the
//! trigger is a ComboBox named by its label, its value the selected text,
//! `expanded` with the list; the list a ListBox of options with their
//! position, the set's size and the active one selected; a press on an
//! option keeps the focus on the trigger. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Role, probe};
use claudius_gpui_theme::ThemeName;
use claudius_select::{Answer, Ids, PageSelect, Spec, sync};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, Modifiers, MouseButton, ParentElement as _,
    Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions,
    div, px, size,
};
use gpui_apple::AppleTextSystem;

const OPTIONS: [&str; 4] = ["user", "feedback", "project", "reference"];

struct Host {
    value: usize,
    open: bool,
    labelled: bool,
    select: Option<PageSelect>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut spec = Spec::new(Ids::new("kind"), OPTIONS, Some(self.value)).open(self.open);
        if self.labelled {
            spec = spec.label("Type");
        }
        sync(&mut self.select, Some(spec), cx);
        let select = self.select.as_ref().map(|s| {
            s.render(ThemeName::Dark, cx, |host: &mut Host, a, _, cx| {
                match a {
                    Answer::Open => host.open = true,
                    Answer::Close => host.open = false,
                    Answer::Pick(i) => {
                        host.value = i;
                        host.open = false;
                    }
                    Answer::Submit => {}
                }
                cx.notify();
            })
        });
        div()
            .size_full()
            .p(px(20.))
            .child(div().w(px(200.)).children(select))
    }
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext, labelled: bool) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Host {
                    value: 1,
                    open: false,
                    labelled,
                    select: None,
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(600.), px(500.)));
    let mut ui = Ui { host, cx };
    ui.settle();
    let host = ui.host.clone();
    ui.cx.update(|window, cx| {
        let select = host
            .read(cx)
            .select
            .as_ref()
            .map(|s| s.focus_handle().clone());
        window.focus(&select.expect("the select"), cx);
    });
    ui.settle();
    ui
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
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

    fn find(&mut self, id: &str) -> Option<probe::Snapshot> {
        self.cx.update(|window, _| probe::find(window, id))
    }

    fn trigger_focused(&mut self) -> bool {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            host.read(cx)
                .select
                .as_ref()
                .is_some_and(|s| s.is_focused(window))
        })
    }
}

#[test]
fn the_trigger_is_a_combobox_named_by_its_label_with_the_selected_text() {
    let mut app = app();
    let mut ui = open(&mut app, true);
    let t = ui.find("kind").expect("the trigger");
    assert_eq!(t.role(), Some(Role::ComboBox));
    assert_eq!(t.name(), Some("Type"));
    assert_eq!(t.value(), Some("feedback"));
    assert_eq!(t.expanded(), Some(false));
    assert!(t.focusable());
    assert!(ui.find("kind-list").is_none(), "closed: no list");
    ui.keys("down");
    assert_eq!(ui.find("kind").expect("the trigger").expanded(), Some(true));
    let list = ui.find("kind-list").expect("the list");
    assert_eq!(list.role(), Some(Role::ListBox));
    assert_eq!(list.name(), Some("Type"));
}

#[test]
fn an_unlabelled_select_has_no_name() {
    let mut app = app();
    let mut ui = open(&mut app, false);
    let t = ui.find("kind").expect("the trigger");
    assert_eq!(t.name(), None);
    assert_eq!(t.value(), Some("feedback"));
}

#[test]
fn the_options_carry_their_place_and_the_active_one_is_selected() {
    let mut app = app();
    let mut ui = open(&mut app, true);
    ui.keys("alt-down");
    for (i, text) in OPTIONS.iter().enumerate() {
        let o = ui
            .find(&format!("kind-option-{text}"))
            .unwrap_or_else(|| panic!("{text}"));
        assert_eq!(o.role(), Some(Role::ListBoxOption));
        assert_eq!(o.name(), Some(*text));
        assert_eq!(o.node().position_in_set(), Some(i + 1));
        assert_eq!(o.node().size_of_set(), Some(OPTIONS.len()));
        // The list opens on the selected option (feedback).
        assert_eq!(o.selected(), Some(i == 1), "{text}");
        assert!(o.clickable());
    }
    ui.keys("down");
    assert_eq!(
        ui.find("kind-option-project").expect("project").selected(),
        Some(true)
    );
    assert_eq!(
        ui.find("kind-option-feedback")
            .expect("feedback")
            .selected(),
        Some(false)
    );
    // Tab never stops on an option: it closes the list and moves on (here,
    // the window's only tab stop: the trigger again).
    assert!(ui.trigger_focused());
    ui.keys("tab");
    assert!(ui.trigger_focused(), "Tab skipped the options");
    assert!(ui.find("kind-list").is_none(), "Tab closed the list");
}

#[test]
fn a_press_on_an_option_keeps_the_focus_on_the_trigger() {
    let mut app = app();
    let mut ui = open(&mut app, true);
    ui.keys("alt-down");
    let at = ui
        .cx
        .debug_bounds("kind-option-reference")
        .expect("the option")
        .center();
    ui.cx
        .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    ui.settle();
    assert!(ui.trigger_focused(), "the press doesn't take the focus");
    ui.cx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    ui.settle();
    assert!(ui.trigger_focused());
    let (value, open) = ui.host.read_with(&ui.cx, |h, _| (h.value, h.open));
    assert_eq!((value, open), (3, false), "picked");
}
