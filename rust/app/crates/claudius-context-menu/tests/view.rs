//! The right-click menu in a headless window (`TestAppContext`, CoreText):
//! a right click on a `TextView` link opens the link menu and a left click
//! still opens the link; a right press over selected text opens the
//! selection menu; a right click on an `Input` opens the field's menu
//! (`field_menu`), whose Cut / Copy / Paste / Select All actions do their
//! job.
//! Each item is "picked" by dispatching its action through
//! `Window::dispatch_action`, as gpui-kit's `NativeMenu` does (the OS menu
//! itself isn't drawn in a headless window).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_context_menu::native::{self, Shown, last_shown};
use claudius_context_menu::rules::{Command, Entry};
use claudius_context_menu::{on_link_click, show_selection_menu};
use gpui::{
    AppContext as _, Bounds, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement,
    Modifiers, MouseButton, ParentElement as _, Pixels, Point, Render, Styled as _, TestAppContext,
    TestDispatcher, VisualTestContext, Window, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::base::TextSelection;
use gpui_kit::component::input::{self, Input, InputState};
use gpui_kit::component::text::TextView;

const HREF: &str = "https://example.com/docs?a=1&b=\"2\"";
/// A link whose handler the OS would launch (U18c4: never opened).
const FILE_HREF: &str = "file:///Applications/Calculator.app";
const PROSE: &str = "alpha beta gamma delta";

struct Host {
    field: Entity<InputState>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(24.))
            .p(px(24.))
            // As the transcript's root: a right press over selected text.
            .on_mouse_down(MouseButton::Right, |e, window, cx| {
                show_selection_menu(e.position, window, cx);
            })
            .child(
                div().debug_selector(|| "link".into()).w(px(400.)).child(
                    TextView::markdown("link-md", format!("[docs]({HREF})"))
                        .selectable(true)
                        .on_link_click(on_link_click),
                ),
            )
            .child(
                div()
                    .debug_selector(|| "prose".into())
                    .w(px(600.))
                    .child(TextView::markdown("prose-md", PROSE).selectable(true)),
            )
            .child(
                div()
                    .debug_selector(|| "field".into())
                    .w(px(300.))
                    .child(Input::new(&self.field)),
            )
            .child(
                div()
                    .debug_selector(|| "file-link".into())
                    .w(px(400.))
                    .child(
                        TextView::markdown("file-link-md", format!("[calculator]({FILE_HREF})"))
                            .selectable(true)
                            .on_link_click(on_link_click),
                    ),
            )
    }
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
}

fn open() -> Ui {
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_context_menu::init(cx);
    });
    let mut host = None;
    let (_, cx) = app.add_window_view(|window, cx| {
        let h = cx.new(|cx| Host {
            field: cx.new(|cx| InputState::new(window, cx)),
        });
        host = Some(h.clone());
        gpui_kit::base::Root::new(h, window, cx)
    });
    let cx = cx.clone();
    cx.simulate_resize(size(px(900.), px(600.)));
    let mut ui = Ui {
        host: host.expect("the host"),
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

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    }

    /// A spot on the first line of `selector`'s text.
    fn on_text(&mut self, selector: &'static str) -> Point<Pixels> {
        let b = self.bounds(selector);
        point(b.origin.x + px(12.), b.origin.y + px(8.))
    }

    fn right_click(&mut self, at: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        self.settle();
    }

    fn shown(&mut self) -> Option<Shown> {
        self.cx.update(|_, cx| last_shown(cx))
    }

    /// Picks the item labelled `label` of the last menu, as the OS menu
    /// would: its action through `Window::dispatch_action`.
    fn pick(&mut self, label: &str) {
        let shown = self.shown().expect("a menu is shown");
        let command = find(&shown.entries, label)
            .unwrap_or_else(|| panic!("no {label} in {:?}", shown.entries))
            .clone();
        self.dispatch(command);
    }

    fn dispatch(&mut self, command: Command) {
        self.cx.update(|window, cx| {
            let action = native::action(&command);
            window.dispatch_action(action, cx);
        });
        self.settle();
    }

    fn clipboard(&mut self) -> Option<String> {
        self.cx
            .update(|_, cx| cx.read_from_clipboard())
            .and_then(|c| c.text())
    }

    fn selected(&mut self) -> String {
        self.cx.update(TextSelection::selected_text)
    }

    fn opened(&mut self) -> Option<String> {
        self.cx.opened_url()
    }

    fn select_drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        self.draw();
        for k in 1..=4 {
            let at = from + (to - from) * (k as f32 / 4.);
            self.cx
                .simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
            self.draw();
        }
        self.cx
            .simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        self.draw();
        self.settle();
    }

    fn draw(&mut self) {
        self.cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }

    fn field_value(&mut self) -> String {
        let field = self.host.read_with(&self.cx, |h, _| h.field.clone());
        self.cx.update(|_, cx| field.read(cx).value().to_string())
    }
}

fn find<'a>(entries: &'a [Entry], label: &str) -> Option<&'a Command> {
    entries.iter().find_map(|e| match e {
        Entry::Item {
            label: l,
            command: Some(c),
            ..
        } if l == label => Some(c),
        Entry::Submenu { items, .. } => find(items, label),
        _ => None,
    })
}

fn labels(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(Entry::label).collect()
}

#[test]
fn a_right_click_on_a_link_opens_the_link_menu_at_the_pointer() {
    let mut ui = open();
    let at = ui.on_text("link");
    ui.right_click(at);
    let shown = ui.shown().expect("the link menu");
    assert_eq!(
        labels(&shown.entries),
        ["Open Link in Browser", "Copy Link Address"]
    );
    assert_eq!(shown.position, at);
    // Not opened by the right click itself.
    assert_eq!(ui.opened(), None);
}

#[test]
fn copy_link_address_copies_the_raw_href() {
    let mut ui = open();
    let at = ui.on_text("link");
    ui.right_click(at);
    ui.pick("Copy Link Address");
    assert_eq!(ui.clipboard().as_deref(), Some(HREF));
    assert_eq!(ui.opened(), None);
}

#[test]
fn open_link_uses_the_opener_a_left_click_uses() {
    let mut ui = open();
    let at = ui.on_text("link");
    ui.right_click(at);
    ui.pick("Open Link in Browser");
    assert_eq!(ui.opened().as_deref(), Some(HREF));

    // A left click on the link still opens it, through the same opener.
    let mut ui = open();
    let at = ui.on_text("link");
    ui.cx.simulate_click(at, Modifiers::none());
    ui.settle();
    assert_eq!(ui.opened().as_deref(), Some(HREF));
    assert_eq!(ui.shown(), None, "no menu on a left click");
}

/// U18e: with the app's router installed (its link-target routing), a
/// click goes there, not to the OS; "Open Link in Browser" still goes to
/// the OS, as `context-menu.ts`'s `openExternal`. Without one a click is
/// the menu's opener again.
#[test]
fn a_click_goes_through_the_apps_router_and_the_menu_item_to_the_os() {
    let routed: std::rc::Rc<std::cell::RefCell<Vec<String>>> = Default::default();
    let mut ui = open();
    let log = routed.clone();
    ui.cx.update(|_, cx| {
        claudius_context_menu::set_click_opener(
            Some(std::rc::Rc::new(move |url: &str, _: &mut gpui::App| {
                log.borrow_mut().push(url.to_owned())
            })),
            cx,
        )
    });
    let at = ui.on_text("link");
    ui.cx.simulate_click(at, Modifiers::none());
    ui.settle();
    assert_eq!(*routed.borrow(), [HREF]);
    assert_eq!(ui.opened(), None);
    ui.right_click(at);
    ui.pick("Open Link in Browser");
    assert_eq!(ui.opened().as_deref(), Some(HREF));
    assert_eq!(routed.borrow().len(), 1);
    // The router gone: a click opens through the OS again.
    let mut ui = open();
    ui.cx
        .update(|_, cx| claudius_context_menu::set_click_opener(None, cx));
    let at = ui.on_text("link");
    ui.cx.simulate_click(at, Modifiers::none());
    ui.settle();
    assert_eq!(ui.opened().as_deref(), Some(HREF));
}

#[test]
fn a_link_in_a_scheme_the_os_would_launch_is_never_opened() {
    // U18c4: the left click refuses it...
    let mut ui = open();
    let at = ui.on_text("file-link");
    ui.cx.simulate_click(at, Modifiers::none());
    ui.settle();
    assert_eq!(ui.opened(), None);
    // ...the menu offers only "Copy Link Address"...
    ui.right_click(at);
    let shown = ui.shown().expect("the link menu");
    assert_eq!(labels(&shown.entries), ["Copy Link Address"]);
    ui.pick("Copy Link Address");
    assert_eq!(ui.clipboard().as_deref(), Some(FILE_HREF));
    // ...and the opener refuses it however it is reached.
    ui.dispatch(Command::OpenExternal(FILE_HREF.to_owned()));
    ui.dispatch(Command::OpenExternal("  javascript:alert(1)".to_owned()));
    ui.dispatch(Command::OpenExternal("vscode://file/tmp/a.rs".to_owned()));
    assert_eq!(ui.opened(), None);
    // An allowed one still goes out.
    ui.dispatch(Command::OpenExternal("mailto:a@b.test".to_owned()));
    assert_eq!(ui.opened().as_deref(), Some("mailto:a@b.test"));
}

#[test]
fn a_right_click_without_a_selection_or_a_link_shows_nothing() {
    let mut ui = open();
    let at = ui.on_text("prose");
    ui.right_click(at);
    assert_eq!(ui.shown(), None);
}

#[test]
fn a_right_press_over_selected_text_opens_the_selection_menu() {
    let mut ui = open();
    let b = ui.bounds("prose");
    let y = b.origin.y + px(8.);
    ui.select_drag(
        point(b.origin.x + px(1.), y),
        point(b.origin.x + px(120.), y),
    );
    let sel = ui.selected();
    assert!(!sel.is_empty(), "the drag selected text");
    ui.right_click(point(b.origin.x + px(30.), y));
    let shown = ui.shown().expect("the selection menu");
    assert_eq!(
        labels(&shown.entries),
        [
            "Copy",
            "Select All",
            "",
            "Copy as Quoted Markdown",
            "Search Web For Selection"
        ]
    );
    // The right press keeps the selection.
    assert_eq!(ui.selected(), sel);

    ui.pick("Copy");
    assert_eq!(ui.clipboard(), Some(sel.clone()));
    ui.pick("Copy as Quoted Markdown");
    // The selection ends with the paragraph's line break.
    let quoted = sel.trim_end_matches('\n').replace('\n', "\n> ");
    let trailing = if sel.ends_with('\n') { "\n>" } else { "" };
    assert_eq!(ui.clipboard(), Some(format!("> {quoted}{trailing}")));
    ui.pick("Google");
    let q = sel.replace(' ', "%20").replace('\n', "%0A");
    assert_eq!(
        ui.opened(),
        Some(format!("https://www.google.com/search?q={q}"))
    );
    ui.pick("DuckDuckGo");
    assert_eq!(ui.opened(), Some(format!("https://duckduckgo.com/?q={q}")));
    // Select All is ⌘A's: all of the text view's text.
    ui.pick("Select All");
    let all = ui.selected();
    assert_eq!(all.trim_end(), PROSE);
}

#[test]
fn a_right_click_on_a_field_opens_the_field_menu() {
    let mut ui = open();
    let at = ui.on_text("field");
    ui.right_click(at);
    // The field's own menu (`field_menu`, in place of gpui-kit's built-in
    // one), which the selection hook doesn't follow with a second.
    let shown = ui.shown().expect("the field menu");
    assert_eq!(shown.position, at);
    assert_eq!(
        labels(&shown.entries),
        ["Cut", "Copy", "Paste", "Select All"]
    );
}

#[test]
fn the_field_menu_s_items_cut_copy_paste_and_select_all() {
    let mut ui = open();
    let field = ui.host.read_with(&ui.cx, |h, _| h.field.clone());
    ui.cx
        .update(|window, cx| field.update(cx, |s, cx| s.focus(window, cx)));
    ui.settle();
    ui.cx.simulate_input("hello world");
    ui.settle();
    assert_eq!(ui.field_value(), "hello world");

    // The items dispatch the field's own actions (the key bindings' and
    // the Edit menu's): `input::{SelectAll, Copy, Cut, Paste}`.
    ui.dispatch(Command::SelectAll);
    ui.dispatch(Command::Copy);
    assert_eq!(ui.clipboard().as_deref(), Some("hello world"));
    assert_eq!(ui.field_value(), "hello world");
    ui.dispatch(Command::Cut);
    assert_eq!(ui.field_value(), "");
    ui.cx
        .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("pasted".into())));
    ui.dispatch(Command::Paste);
    assert_eq!(ui.field_value(), "pasted");
    // And they are the very actions the key bindings fire.
    for (command, action) in [
        (Command::Cut, &input::Cut as &dyn gpui::Action),
        (Command::Copy, &input::Copy),
        (Command::Paste, &input::Paste),
        (Command::SelectAll, &input::SelectAll),
    ] {
        assert!(native::action(&command).partial_eq(action), "{command:?}");
    }
}

#[test]
fn an_empty_menu_is_not_shown() {
    // `if (template.length === 0) return;`
    let mut ui = open();
    let shown = ui.cx.update(|window, cx| {
        claudius_context_menu::show(
            &claudius_context_menu::Target::selection(" \n"),
            point(px(10.), px(10.)),
            window,
            cx,
        )
    });
    assert!(!shown);
    assert_eq!(ui.shown(), None);
    // A blank window selection: no selection menu.
    let shown = ui
        .cx
        .update(|window, cx| show_selection_menu(point(px(10.), px(10.)), window, cx));
    assert!(!shown);
    let shown = ui.cx.update(|window, cx| {
        claudius_context_menu::show(
            &claudius_context_menu::Target::link("https://a/"),
            point(px(10.), px(10.)),
            window,
            cx,
        )
    });
    assert!(shown);
    assert_eq!(ui.shown().map(|s| s.entries.len()), Some(2));
}

#[test]
fn chat_host_enables_new_chat_quick_actions_and_append_selection() {
    let mut ui = open();
    let started: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let appended: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let started_ref = started.clone();
    let appended_ref = appended.clone();
    ui.cx.update(|_, cx| {
        native::set_host(claudius_context_menu::Host { chat: true }, cx);
        cx.on_action(move |a: &native::StartNewChatWithText, _| {
            started_ref.lock().unwrap().push(a.text.clone());
        });
        cx.on_action(move |a: &native::AppendToComposer, _| {
            appended_ref.lock().unwrap().push(a.text.clone());
        });
    });

    let b = ui.bounds("prose");
    let y = b.origin.y + px(8.);
    ui.select_drag(
        point(b.origin.x + px(1.), y),
        point(b.origin.x + px(120.), y),
    );
    let sel = ui.selected();
    assert!(!sel.is_empty(), "the drag selected text");

    ui.right_click(point(b.origin.x + px(30.), y));
    let shown = ui.shown().expect("the selection menu with chat moves");
    let new_chat_label = format!(
        "Start New Chat With \"{}\"",
        claudius_context_menu::rules::truncate_preview(&sel)
    );
    assert_eq!(
        labels(&shown.entries),
        [
            "Copy",
            "Select All",
            "",
            new_chat_label.as_str(),
            "Append Selection to Current Chat",
            "Copy as Quoted Markdown",
            "Quick Actions",
            "Search Web For Selection",
        ]
    );

    ui.pick(&new_chat_label);
    ui.pick("Explain This");
    ui.pick("Summarize This");
    ui.pick("Append Selection to Current Chat");

    assert_eq!(
        *started.lock().unwrap(),
        vec![
            sel.clone(),
            format!("{}{sel}", claudius_context_menu::rules::EXPLAIN_TEMPLATE),
            format!("{}{sel}", claudius_context_menu::rules::SUMMARIZE_TEMPLATE),
        ]
    );
    assert_eq!(*appended.lock().unwrap(), vec![sel]);
}
