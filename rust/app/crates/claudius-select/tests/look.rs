//! What U37a added for the remaining pages' selects, in a headless window
//! (`TestAppContext`, CoreText): options named by their keys (an
//! `<option>`'s `value`) rather than their text, a select as wide as its
//! widest option (one without `w-full`), and the text size; U37c3's
//! trigger text line; U37c4's trigger text inset. macOS (the CoreText text
//! system).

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
    /// U37c3: both triggers' text line, and the scope trigger's height.
    line: Option<f32>,
    height: Option<f32>,
    /// U37c4: opt-in extra left inset on both triggers' text.
    text_inset: Option<f32>,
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
        let mut scope = Spec::new(Ids::new("scope"), SCOPES, Some(self.scope))
            .keys(KEYS)
            .open(self.scope_open)
            .look(Look {
                height: self.height,
                ..Look::default()
            });
        let mut kind = Spec::new(Ids::new("kind"), TYPES, Some(self.kind))
            .open(self.kind_open)
            .look(Look {
                fit: true,
                text_size: if self.small { 11. } else { 12. },
                pad_y: 4.,
                ..Look::default()
            });
        if let Some(line) = self.line {
            scope = scope.line_height(line);
            kind = kind.line_height(line);
        }
        if let Some(inset) = self.text_inset {
            scope = scope.text_inset(inset);
            kind = kind.text_inset(inset);
        }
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
                    line: None,
                    height: None,
                    text_inset: None,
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

/// U37c3: `Spec::line_height` sets the trigger's text line. Without it the
/// text keeps GPUI's line (1.618 times the text), as before. Chromium draws
/// a `<select>`'s line `normal` (16 px for Geist at 12 px) whatever its CSS
/// says, so a page that sets it gets the browser's box: the default
/// `px-2 py-1.5 text-xs` trigger is 1 + 6 + 16 + 6 + 1 = 30 px, and in a
/// taller box (Memory's 32 px, `Look::height`) the line is centered. The
/// open list keeps its own line.
#[test]
fn a_line_height_sets_the_trigger_s_text_line() {
    let mut app = app();
    let mut ui = open(&mut app);
    // `(text's top in the trigger, text's height, trigger's height)`.
    let line = |ui: &mut Ui, id: &str| {
        let trigger = ui.bounds(id);
        let text = ui.bounds(&format!("{id}-text"));
        (
            f32::from(text.top() - trigger.top()),
            f32::from(text.size.height),
            f32::from(trigger.size.height),
        )
    };
    // GPUI's line: 1.618 * 12 = 19.42 px, rounded up to the 2x device
    // pixel.
    assert_eq!(line(&mut ui, "scope"), (7., 19.5, 33.5));
    assert_eq!(line(&mut ui, "kind"), (5., 19.5, 29.5));
    ui.click("scope");
    let option = ui.bounds("scope-option-user").size.height;
    ui.click("scope");

    ui.update(|h| h.line = Some(16.));
    assert_eq!(line(&mut ui, "scope"), (7., 16., 30.));
    // The fitted select too (`py-1`): 1 + 4 + 16 + 4 + 1.
    assert_eq!(line(&mut ui, "kind"), (5., 16., 26.));
    // The list's options keep their line.
    ui.click("scope");
    assert_eq!(ui.bounds("scope-option-user").size.height, option);
    ui.click("scope");

    // A taller box centers the line: 1 + 6 + 1 above it, 1 + 6 + 1 under.
    ui.update(|h| h.height = Some(32.));
    assert_eq!(line(&mut ui, "scope"), (8., 16., 32.));

    // Another line.
    ui.update(|h| {
        h.height = None;
        h.line = Some(20.);
    });
    assert_eq!(line(&mut ui, "scope"), (7., 20., 34.));

    // And back to GPUI's.
    ui.update(|h| h.line = None);
    assert_eq!(line(&mut ui, "scope"), (7., 19.5, 33.5));

    let spec = Spec::new(Ids::new("x"), TYPES, None);
    assert_eq!(spec.line_height, None);
    assert_eq!(spec.line_height(16.).line_height, Some(16.));
}

/// U37c4: `Spec::text_inset` shifts only the trigger's text right by that
/// amount (default `0.0`: text starts at `1 + pad_x`), without moving the
/// chevron or the dropdown options' text.
#[test]
fn a_text_inset_shifts_only_the_trigger_s_text() {
    let mut app = app();
    let mut ui = open(&mut app);

    let text_x = |ui: &mut Ui, id: &str| {
        let trigger = ui.bounds(id);
        let text = ui.bounds(&format!("{id}-text"));
        f32::from(text.left() - trigger.left())
    };
    let chevron_right_inset = |ui: &mut Ui, id: &str| {
        let trigger = ui.bounds(id);
        let chevron = ui.bounds(&format!("{id}-chevron"));
        f32::from(trigger.right() - chevron.right())
    };

    // Default `Look` (`pad_x = 8`, `border = 1`): trigger text starts at 9 px.
    assert_eq!(text_x(&mut ui, "scope"), 9.);
    assert_eq!(text_x(&mut ui, "kind"), 9.);
    assert_eq!(chevron_right_inset(&mut ui, "scope"), 9.);
    assert_eq!(chevron_right_inset(&mut ui, "kind"), 9.);
    let scope_chevron_before = ui.bounds("scope-chevron");

    // Option text starts at `pad_x` (8 px) inside its option row.
    ui.click("scope");
    let opt = ui.bounds("scope-option-user");
    let opt_text = ui.bounds("scope-option-user-text");
    assert_eq!(f32::from(opt_text.left() - opt.left()), 8.);
    ui.click("scope");

    // Setting `text_inset(4.)` shifts only the trigger's text (+4 px -> 13 px).
    ui.update(|h| h.text_inset = Some(4.));
    assert_eq!(text_x(&mut ui, "scope"), 13.);
    assert_eq!(text_x(&mut ui, "kind"), 13.);
    // Chevron does not move on the full-width select, and keeps its right
    // padding on the fitted select.
    assert_eq!(ui.bounds("scope-chevron"), scope_chevron_before);
    assert_eq!(chevron_right_inset(&mut ui, "scope"), 9.);
    assert_eq!(chevron_right_inset(&mut ui, "kind"), 9.);
    // Dropdown option text does not move.
    ui.click("scope");
    let opt_after = ui.bounds("scope-option-user");
    let opt_text_after = ui.bounds("scope-option-user-text");
    assert_eq!(f32::from(opt_text_after.left() - opt_after.left()), 8.);
    ui.click("scope");

    // Clearing the inset returns the trigger's text to `1 + pad_x`.
    ui.update(|h| h.text_inset = None);
    assert_eq!(text_x(&mut ui, "scope"), 9.);
    assert_eq!(text_x(&mut ui, "kind"), 9.);

    let spec = Spec::new(Ids::new("x"), TYPES, None);
    assert_eq!(spec.text_inset, 0.);
    assert_eq!(spec.text_inset(4.).text_inset, 4.);
}
