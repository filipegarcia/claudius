//! What U37a added for the remaining pages' selects, in a headless window
//! (`TestAppContext`, CoreText): options named by their keys (an
//! `<option>`'s `value`) rather than their text, a select as wide as its
//! widest option (one without `w-full`), and the text size. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_select::{Answer, Ids, Look, PageSelect, Spec, sync};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, Modifiers, ParentElement as _, Render,
    Styled as _, TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px,
    size,
};
use gpui_apple::AppleTextSystem;

const SCOPES: [&str; 3] = [
    "project (.mcp.json)",
    "user (settings.json)",
    "local (settings.local.json)",
];
const KEYS: [&str; 3] = ["project", "user", "local"];
const TYPES: [&str; 5] = ["string", "number", "boolean", "array", "object"];

struct Host {
    scope: usize,
    scope_open: bool,
    kind: usize,
    kind_open: bool,
    small: bool,
    scope_select: Option<PageSelect>,
    kind_select: Option<PageSelect>,
    answers: Vec<(&'static str, Answer)>,
}

impl Host {
    fn apply(&mut self, which: &'static str, a: Answer) {
        self.answers.push((which, a));
        let (value, open) = match which {
            "scope" => (&mut self.scope, &mut self.scope_open),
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
        let scope = Spec::new(Ids::new("scope"), SCOPES, Some(self.scope))
            .keys(KEYS)
            .open(self.scope_open);
        let kind = Spec::new(Ids::new("kind"), TYPES, Some(self.kind))
            .open(self.kind_open)
            .look(Look {
                fit: true,
                text_size: if self.small { 11. } else { 12. },
                pad_y: 4.,
                ..Look::default()
            });
        sync(&mut self.scope_select, Some(scope), cx);
        sync(&mut self.kind_select, Some(kind), cx);
        let s = self.scope_select.as_ref().unwrap().render(
            ThemeName::Dark,
            cx,
            |h: &mut Host, a, _, cx| {
                h.apply("scope", a);
                cx.notify();
            },
        );
        let k = self.kind_select.as_ref().unwrap().render(
            ThemeName::Light,
            cx,
            |h: &mut Host, a, _, cx| {
                h.apply("kind", a);
                cx.notify();
            },
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(16.))
            .child(div().w(px(300.)).child(s))
            .child(div().flex().items_center().gap(px(8.)).child(k))
    }
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext) -> Ui {
    let (handle, host) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Host {
                    scope: 0,
                    scope_open: false,
                    kind: 0,
                    kind_open: false,
                    small: false,
                    scope_select: None,
                    kind_select: None,
                    answers: Vec::new(),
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

    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} not drawn"))
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn click(&mut self, selector: &str) {
        let b = self.bounds(selector);
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn update(&mut self, f: impl FnOnce(&mut Host)) {
        let host = self.host.clone();
        self.cx.update(|_, cx| {
            host.update(cx, |h, cx| {
                f(h);
                cx.notify();
            })
        });
        self.settle();
    }

    fn read<T>(&mut self, f: impl FnOnce(&Host) -> T) -> T {
        self.host.read_with(&self.cx, |h, _| f(h))
    }
}

#[test]
fn keyed_options_are_named_by_their_values() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("scope");
    for key in KEYS {
        assert!(ui.drawn(&format!("scope-option-{key}")), "{key}");
    }
    assert!(!ui.drawn("scope-option-user (settings.json)"));
    ui.click("scope-option-local");
    assert_eq!(ui.read(|h| h.scope), 2);
    assert_eq!(
        ui.read(|h| h.answers.last().copied()),
        Some(("scope", Answer::Pick(2)))
    );
    // The trigger shows the option's text, not its key.
    let w = ui.bounds("scope").size.width;
    assert_eq!(w, px(300.), "w-full: its parent's width");
}

#[test]
fn a_fitted_select_is_as_wide_as_its_widest_option() {
    let mut app = app();
    let mut ui = open(&mut app);
    let first = ui.bounds("kind");
    assert!(first.size.width < px(200.), "{:?}", first.size.width);
    // "boolean" is the widest: the width doesn't follow the selection.
    for (i, t) in TYPES.iter().enumerate().skip(1) {
        ui.update(|h| h.kind = i);
        assert_eq!(ui.bounds("kind").size.width, first.size.width, "{t}");
    }
    // One line high, whatever the hidden options.
    ui.update(|h| h.kind = 0);
    let one_line = ui.bounds("kind").size.height;
    assert!(one_line < px(30.), "{one_line:?}");
    // Its list is at least as wide as the trigger and picks.
    ui.click("kind");
    assert!(ui.bounds("kind-list").size.width >= first.size.width);
    ui.click("kind-option-object");
    assert_eq!(ui.read(|h| h.kind), 4);
    // `text-[11px]` makes it narrower and shorter.
    ui.update(|h| h.small = true);
    let small = ui.bounds("kind");
    assert!(small.size.width < first.size.width);
    assert!(small.size.height < one_line);
}

#[test]
fn spec_option_ids_follow_the_keys_or_the_text() {
    let s = Spec::new(Ids::new("mcp-form-scope"), SCOPES, Some(0)).keys(KEYS);
    assert_eq!(s.option_id(1), "mcp-form-scope-option-user");
    assert_eq!(s.text().as_ref(), "project (.mcp.json)");
    let s = Spec::new(Ids::new("t").options("t"), TYPES, None);
    assert_eq!(s.option_id(3), "t-array");
    assert_eq!(s.option_id(9), "t-");
    // Fewer keys than options: the rest go by their text.
    let s = Spec::new(Ids::new("x").options("x"), TYPES, None).keys(["s"]);
    assert_eq!(s.option_id(0), "x-s");
    assert_eq!(s.option_id(1), "x-number");
    let d = Look::default();
    assert_eq!(
        (d.text_size, d.on_panel, d.focus_accent, d.fit),
        (12., false, false, false)
    );
}
