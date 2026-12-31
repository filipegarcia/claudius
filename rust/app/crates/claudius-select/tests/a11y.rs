//! The select's accessibility (U22h) through claudius-a11y's probe: the
//! trigger is a ComboBox named by its label, its value the selected text,
//! `expanded` with the list; the list a ListBox of options with their
//! position, the set's size and the active one selected; a press on an
//! option keeps the focus on the trigger. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{Role, Tree, probe};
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

    fn combobox_focused(&mut self) -> bool {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            host.read(cx)
                .select
                .as_ref()
                .is_some_and(|s| s.focus_handle().is_focused(window))
        })
    }

    fn listbox_focused(&mut self) -> bool {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            host.read(cx)
                .select
                .as_ref()
                .is_some_and(|s| s.list_focus_handle().is_focused(window))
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
    assert!(ui.combobox_focused(), "focus returned to the ComboBox");
}

/// U22h3: while open, focus moves to the `ListBox` ancestor inside `deferred`
/// so GPUI's `focus_is_ancestor_of_current` honours `aria_active_descendant`
/// on the active `ListBoxOption`; navigating with all list keys never panics,
/// and Escape / Enter return focus to the `ComboBox` trigger.
#[test]
fn open_list_focuses_listbox_ancestor_and_navigates_without_panicking() {
    let mut app = app();
    let mut ui = open(&mut app, true);
    assert!(ui.combobox_focused(), "closed: ComboBox holds focus");
    assert!(!ui.listbox_focused());

    ui.keys("alt-down");
    let list = ui.find("kind-list").expect("the list");
    assert_eq!(list.role(), Some(Role::ListBox));
    assert!(list.focusable(), "open ListBox is focusable");
    assert!(ui.listbox_focused(), "open: ListBox holds focus");
    assert!(!ui.combobox_focused());
    assert!(ui.trigger_focused(), "PageSelect::is_focused stays true");

    // Every option is a descendant of the focused ListBox.
    for text in OPTIONS {
        let opt = ui.find(&format!("kind-option-{text}")).expect(text);
        assert!(
            opt.path.iter().any(|seg| seg == "kind-list"),
            "option {text} path {:?} must descend from kind-list",
            opt.path
        );
    }

    // Navigate with Down, Up, PageDown, PageUp, End, Home.
    let checks: [(&str, usize); 6] = [
        ("down", 2),
        ("up", 1),
        ("pagedown", 3),
        ("pageup", 0),
        ("end", 3),
        ("home", 0),
    ];
    for (key, expected) in checks {
        ui.keys(key);
        assert!(ui.listbox_focused(), "{key}: ListBox keeps focus");
        for (i, text) in OPTIONS.iter().enumerate() {
            let opt = ui.find(&format!("kind-option-{text}")).expect(text);
            assert_eq!(
                opt.selected(),
                Some(i == expected),
                "{key}: expected active={expected}, option {text}"
            );
        }
    }

    // Escape closes without picking and returns focus to the ComboBox.
    ui.keys("escape");
    assert!(ui.find("kind-list").is_none());
    assert!(ui.combobox_focused(), "Escape returns focus to ComboBox");
    assert!(!ui.listbox_focused());
    assert_eq!(ui.host.read_with(&ui.cx, |h, _| h.value), 1);

    // Space reopens on ListBox, Down moves, Enter picks and returns focus.
    ui.keys("space");
    assert!(ui.listbox_focused(), "Space focuses ListBox");
    ui.keys("down");
    ui.keys("enter");
    assert!(ui.find("kind-list").is_none());
    assert!(ui.combobox_focused(), "Enter returns focus to ComboBox");
    assert_eq!(ui.host.read_with(&ui.cx, |h, _| h.value), 2);
}

#[test]
fn programmatic_open_hands_focus_to_the_listbox() {
    let mut app = app();
    let mut ui = open(&mut app, true);
    assert!(ui.combobox_focused());
    let host = ui.host.clone();
    ui.cx.update(|_, cx| {
        host.update(cx, |h, cx| {
            h.open = true;
            cx.notify();
        });
    });
    ui.settle();
    assert!(
        ui.listbox_focused(),
        "programmatic open moves focus to ListBox"
    );
    ui.keys("escape");
    assert!(ui.combobox_focused(), "Escape returns focus to ComboBox");
}

#[test]
fn tab_from_open_list_closes_and_advances_in_page_tab_order() {
    use gpui::{FocusHandle, InteractiveElement as _};

    struct Form {
        before: FocusHandle,
        after: FocusHandle,
        open: bool,
        value: usize,
        select: Option<PageSelect>,
    }

    impl Render for Form {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let spec = Spec::new(Ids::new("kind"), OPTIONS, Some(self.value))
                .label("Type")
                .open(self.open);
            sync(&mut self.select, Some(spec), cx);
            let select = self.select.as_ref().map(|s| {
                s.render(ThemeName::Dark, cx, |form: &mut Form, a, _, cx| {
                    match a {
                        Answer::Open => form.open = true,
                        Answer::Close => form.open = false,
                        Answer::Pick(i) => {
                            form.value = i;
                            form.open = false;
                        }
                        Answer::Submit => {}
                    }
                    cx.notify();
                })
            });
            div()
                .size_full()
                .p(px(20.))
                .child(div().id("before").track_focus(&self.before).h(px(20.)))
                .child(div().w(px(200.)).children(select))
                .child(div().id("after").track_focus(&self.after).h(px(20.)))
        }
    }

    let app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (handle, form) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| Form {
                    before: cx.focus_handle().tab_stop(true),
                    after: cx.focus_handle().tab_stop(true),
                    open: false,
                    value: 0,
                    select: None,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(600.), px(500.)));
    let settle = |cx: &mut VisualTestContext| {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        cx.run_until_parked();
    };
    settle(&mut cx);

    // Focus the select and open it.
    cx.update(|window, cx| {
        let focus = form
            .read(cx)
            .select
            .as_ref()
            .unwrap()
            .focus_handle()
            .clone();
        window.focus(&focus, cx);
    });
    settle(&mut cx);
    cx.simulate_keystrokes("space");
    settle(&mut cx);
    let list_focused = cx.update(|window, cx| {
        form.read(cx)
            .select
            .as_ref()
            .unwrap()
            .list_focus_handle()
            .is_focused(window)
    });
    assert!(list_focused, "open list holds focus");

    // Tab closes the list and advances to `after` (not wrapping to `before`).
    cx.simulate_keystrokes("tab");
    settle(&mut cx);
    let (open, after_focused, before_focused) = cx.update(|window, cx| {
        let f = form.read(cx);
        (
            f.open,
            f.after.is_focused(window),
            f.before.is_focused(window),
        )
    });
    assert!(!open, "Tab closed the list");
    assert!(
        after_focused,
        "Tab advanced to the next control in page order"
    );
    assert!(!before_focused, "Tab did not wrap to the first control");
}

/// U22n: with an assistive technology connected (the test window's hook), a
/// click on the trigger opens the list with the focus on it, and GPUI's tree
/// reports the active option as the focus. GPUI allows one focus report a
/// frame (a debug panic otherwise): the click used to leave the focus on the
/// trigger, which reported it before the list's prepaint moved it.
#[test]
fn a_click_opens_the_list_and_the_tree_reports_its_active_option() {
    let mut app = app();
    let mut ui = open(&mut app, true);
    assert!(ui.cx.simulate_a11y_activation());
    ui.settle();
    let at = ui.cx.debug_bounds("kind").expect("the trigger").center();
    ui.cx.simulate_click(at, Modifiers::none());
    ui.settle();
    assert!(ui.listbox_focused());
    let tree = ui
        .cx
        .update(|window, _| Tree::of(window))
        .expect("the tree");
    let combo = tree.find(Role::ComboBox, "Type").expect("the trigger");
    assert_eq!(tree.node(combo).unwrap().is_expanded(), Some(true));
    let focus = tree.node(tree.focus()).unwrap();
    assert_eq!(focus.role(), Role::ListBoxOption);
    assert_eq!(focus.label(), Some("feedback"));
    assert_eq!(focus.is_selected(), Some(true));
}

/// U22n: the same for a list the page opens while the trigger has the focus.
#[test]
fn a_programmatic_open_reports_one_focus_while_a_reader_is_connected() {
    let mut app = app();
    let mut ui = open(&mut app, true);
    assert!(ui.cx.simulate_a11y_activation());
    ui.settle();
    assert!(ui.combobox_focused());
    let host = ui.host.clone();
    ui.cx.update(|_, cx| {
        host.update(cx, |h, cx| {
            h.open = true;
            cx.notify();
        });
    });
    ui.settle();
    assert!(ui.listbox_focused());
    let tree = ui
        .cx
        .update(|window, _| Tree::of(window))
        .expect("the tree");
    let focus = tree.node(tree.focus()).unwrap();
    assert_eq!(focus.role(), Role::ListBoxOption);
    assert_eq!(focus.label(), Some("feedback"));
}

/// An assistive technology can press the trigger, which opens the list and
/// closes it again.
#[test]
fn a_press_opens_the_list() {
    let mut app = app();
    let mut ui = open(&mut app, true);
    assert!(ui.cx.simulate_a11y_activation());
    for want in [true, false] {
        ui.cx.run_until_parked();
        let tree = ui.cx.update(|window, _| Tree::of(window)).unwrap();
        let trigger = tree.find_all(|n| n.role() == Role::ComboBox)[0];
        let click = gpui_kit::accesskit::Action::Click;
        assert!(tree.node(trigger).unwrap().supports_action(click));
        ui.cx
            .simulate_a11y_action(gpui_kit::accesskit::ActionRequest {
                action: click,
                target_tree: gpui_kit::accesskit::TreeId::ROOT,
                target_node: trigger,
                data: None,
            });
        ui.cx.run_until_parked();
        let host = ui.host.clone();
        assert_eq!(ui.cx.update(|_, cx| host.read(cx).open), want);
    }
}
