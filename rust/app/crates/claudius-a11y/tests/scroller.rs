//! Chromium's keyboard-focusable scrollers (U22k2d1b), replayed from
//! `tests/fixtures/keyboard_scrollers.tsv` (recorded in Chromium 147 by
//! `rust/scripts/keyboard-scrollers-golden.mjs`) in a headless window under
//! gpui-kit's `Root` (its Tab / Shift-Tab, as the app's windows): a box
//! that opts in with `keyboard_scroll` is a tab stop while it overflows and
//! holds no other Tab stop, its keys scroll it by Chromium's steps, a key it
//! can't take goes on to the area around it, and Tab's ring is drawn on it.
//! Its name while focused (U22k2d1m10), where the keys go after a click
//! (U22k2d1m11) and how its scroll moves (U22k2d1m13).
//! macOS (the CoreText text system, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, field, probe, scroller};
use claudius_gpui_theme::{ThemeName, tab_text::tab_text};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, div, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::Focusable as _;
use gpui_kit::component::input::{Input, InputState};

/// The fixture's lines, split at the tabs, comments left out.
fn fixture(kind: &str) -> Vec<Vec<String>> {
    include_str!("fixtures/keyboard_scrollers.tsv")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split('\t').map(str::to_owned).collect::<Vec<_>>())
        .filter(|cols| cols[0] == kind)
        .collect()
}

/// A Playwright key (`Meta+ArrowDown`) as GPUI's keystroke (`cmd-down`).
fn gpui_key(key: &str) -> String {
    key.split('+')
        .map(|part| match part {
            "Meta" => "cmd",
            "Alt" => "alt",
            "Control" => "ctrl",
            "Shift" => "shift",
            "ArrowDown" => "down",
            "ArrowUp" => "up",
            "ArrowRight" => "right",
            "ArrowLeft" => "left",
            "PageDown" => "pagedown",
            "PageUp" => "pageup",
            "Space" => "space",
            "Home" => "home",
            "End" => "end",
            "Enter" => "enter",
            "Tab" => "tab",
            "Escape" => "escape",
            other => panic!("no GPUI key for {other}"),
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// `key` (`cmd-down`) as a keystroke.
fn keystroke(key: &str) -> Keystroke {
    // `Keystroke::parse` takes a `&'static str`.
    let key: &'static str = Box::leak(key.to_owned().into_boxed_str());
    Keystroke::parse(key).unwrap()
}

/// What the box under test (`s`, 200 px wide) holds: the fixture's cases
/// and a few of the port's own.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    /// 1200 px down, nothing focusable.
    Overflow,
    /// 60 px: no overflow.
    Fits,
    /// A button half way down.
    Button,
    BareButton,
    /// A text field half way down (`scroll::field`).
    Field,
    /// A disabled button the page leaves unfocusable (`<button disabled>`).
    Disabled,
    /// A focusable button that is `a11y_disabled` (`aria-disabled`).
    AriaDisabled,
    /// A focusable element that is no tab stop (`tabindex="-1"`).
    Minus1,
    /// 600 px across, 60 down, scrolling across only.
    Sideways,
    /// 1200 px down, `overflow: hidden`.
    Hidden,
    /// A keyboard scroller 60 px tall that overflows, inside.
    Nested,
    /// The same that fits.
    NestedFit,
    /// 600 by 1200, scrolling both ways.
    Both,
    /// Content this tall: overflowing by less than a pixel.
    Over(f32),
    /// Overflowing, with a role of its own.
    Named,
    /// `filler` px down, `box_h` tall, a button when `added`.
    Live,
    /// A 60 px box (200 inside) 20 px down a 100 px area (`o`) 680 tall.
    Chain,
    /// The overflowing box 150 px down a 100 px area (`o`).
    Reveal,
    /// Two overflowing boxes `a` and `b` (`gap` between them) in a 300 px
    /// area `o`, and `pad` below the page's buttons (the fixture's `press`
    /// page).
    Siblings,
    /// The fixture's `name` box: two lines of text 600 px apart, the last
    /// one `last`; with `label`, labelled "Log".
    Name,
    /// The fixture's `pre` name box: a `tab_text` with runs of white space.
    NamePre,
    /// `lines` one-line blocks of text, then 600 px of nothing.
    NameBlocks,
}

impl Case {
    fn of(name: &str) -> Case {
        match name {
            "overflow" => Case::Overflow,
            "fits" => Case::Fits,
            "button" => Case::Button,
            "field" => Case::Field,
            "disabled" => Case::Disabled,
            "minus1" => Case::Minus1,
            "sideways" => Case::Sideways,
            "hidden" => Case::Hidden,
            "nested" => Case::Nested,
            "nestedfit" => Case::NestedFit,
            "both" => Case::Both,
            "over002" => Case::Over(100.02),
            "over04" => Case::Over(100.4),
            other => panic!("no case {other}"),
        }
    }
}

/// The ways a box scrolls.
#[derive(Clone, Copy)]
enum Way {
    Y,
    X,
    Both,
    Hidden,
}

/// A block of fixed size; `id`'d ones are drawn where the probe sees them.
fn block(id: Option<&'static str>, w: f32, h: f32) -> AnyElement {
    let d = div().flex_none().w(px(w)).h(px(h));
    match id {
        Some(id) => d.id(id).a11y().into_any_element(),
        None => d.into_any_element(),
    }
}

/// A keyboard scroller 200 px wide and `h` tall: through the page's
/// `handle` when there is one (a `scroll_focus_into_view` area), else its
/// own (`.a11y()`).
fn boxed(
    id: &'static str,
    h: f32,
    way: Way,
    handle: Option<&ScrollHandle>,
    role: Option<Role>,
    children: Vec<AnyElement>,
) -> AnyElement {
    let d = div()
        .id(id)
        .flex_none()
        .w(px(200.))
        .h(px(h))
        .flex()
        .flex_col();
    let d = match role {
        Some(role) => d.role(role),
        None => d,
    };
    let d = match way {
        Way::Y => d.overflow_y_scroll(),
        Way::X => d.overflow_x_scroll(),
        Way::Both => d.overflow_scroll(),
        Way::Hidden => d.overflow_hidden(),
    }
    .children(children);
    match handle {
        Some(handle) => d
            .scroll_focus_into_view(handle)
            .keyboard_scroll(ThemeName::Dark)
            .into_any_element(),
        None => d.a11y().keyboard_scroll(ThemeName::Dark).into_any_element(),
    }
}

struct Page {
    /// The page's own focus (not a tab stop), as the shell focuses a page;
    /// it takes the focus back when the focused element leaves the tree,
    /// as the shell does (Chromium's body).
    focus: FocusHandle,
    before: FocusHandle,
    after: FocusHandle,
    /// The button inside (`Button`, `AriaDisabled`, `Live`).
    inner: FocusHandle,
    /// The focusable element that is no tab stop (`Minus1`).
    minus1: FocusHandle,
    field: Entity<InputState>,
    case: Case,
    filler: f32,
    box_h: f32,
    added: bool,
    /// `s` scrolls through this handle (`area`).
    s: ScrollHandle,
    area: bool,
    /// The area around it (`Chain`, `Reveal`).
    outer: ScrollHandle,
    /// Focus handles (no tab stops) on wrappers around `s` and the nested
    /// `inner` box: the toolkit keeps a keyboard scroller's own handle, so
    /// the test tells which holds the focus by the wrapper that contains
    /// it.
    wrap_s: FocusHandle,
    wrap_inner: FocusHandle,
    /// `Siblings`: wrappers around `a` and `b`, as `wrap_s`, and their
    /// handles.
    wrap_a: FocusHandle,
    wrap_b: FocusHandle,
    a: ScrollHandle,
    b: ScrollHandle,
    /// `Name`: the last line's text, and whether the box is labelled.
    last: SharedString,
    label: bool,
    /// `NameBlocks`.
    lines: usize,
    _lost: Option<Subscription>,
}

impl Page {
    fn button(id: &'static str, focus: &FocusHandle) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .track_focus(focus)
            .flex_none()
            .w(px(80.))
            .h(px(24.))
            .pressable(Role::Button, id, ThemeName::Dark)
    }

    /// `element` in a wrapper tracking `focus` (see `wrap_s`).
    fn wrap(focus: &FocusHandle, element: AnyElement) -> AnyElement {
        div()
            .track_focus(focus)
            .flex_none()
            .child(element)
            .into_any_element()
    }

    fn body(&self) -> AnyElement {
        let handle = self.area.then_some(&self.s);
        let wrap_s = |e| Page::wrap(&self.wrap_s, e);
        let top = |w, h| block(Some("s-top"), w, h);
        let middle = |child: AnyElement| vec![top(200., 600.), child, block(None, 200., 600.)];
        let s = |way, children| wrap_s(boxed("s", 100., way, handle, None, children));
        match self.case {
            Case::Overflow => s(Way::Y, vec![top(200., 1200.)]),
            Case::Fits => s(Way::Y, vec![top(200., 60.)]),
            Case::Button => s(
                Way::Y,
                middle(Page::button("inner", &self.inner).a11y().into_any_element()),
            ),
            Case::BareButton => s(
                Way::Y,
                middle(Page::button("inner", &self.inner).into_any_element()),
            ),
            Case::Field => s(
                Way::Y,
                middle(
                    field(
                        div()
                            .id("inner-frame")
                            .flex_none()
                            .w(px(200.))
                            .child(Input::new(&self.field).aria_label("In"))
                            .a11y(),
                    )
                    .into_any_element(),
                ),
            ),
            Case::Disabled => s(
                Way::Y,
                middle(
                    div()
                        .id("inner")
                        .flex_none()
                        .w(px(80.))
                        .h(px(24.))
                        .role(Role::Button)
                        .aria_label("in")
                        .a11y_disabled(true)
                        .into_any_element(),
                ),
            ),
            Case::AriaDisabled => s(
                Way::Y,
                middle(
                    Page::button("inner", &self.inner)
                        .a11y_disabled(true)
                        .into_any_element(),
                ),
            ),
            Case::Minus1 => s(
                Way::Y,
                middle(
                    div()
                        .id("inner")
                        .track_focus(&self.minus1)
                        .flex_none()
                        .w(px(80.))
                        .h(px(24.))
                        .a11y()
                        .into_any_element(),
                ),
            ),
            Case::Sideways => s(Way::X, vec![top(600., 60.)]),
            Case::Hidden => s(Way::Hidden, vec![top(200., 1200.)]),
            Case::Nested | Case::NestedFit => {
                let inside = if self.case == Case::Nested { 200. } else { 40. };
                s(
                    Way::Y,
                    vec![
                        top(200., 20.),
                        Page::wrap(
                            &self.wrap_inner,
                            boxed(
                                "inner",
                                60.,
                                Way::Y,
                                None,
                                None,
                                vec![block(Some("inner-top"), 200., inside)],
                            ),
                        ),
                        block(None, 200., 600.),
                    ],
                )
            }
            Case::Both => s(Way::Both, vec![top(600., 1200.)]),
            Case::Over(h) => s(Way::Y, vec![top(200., h)]),
            Case::Named => wrap_s(boxed(
                "s",
                100.,
                Way::Y,
                handle,
                Some(Role::Document),
                vec![top(200., 1200.)],
            )),
            Case::Live => {
                let mut children = vec![top(200., self.filler)];
                if self.added {
                    children.push(Page::button("inner", &self.inner).a11y().into_any_element());
                }
                wrap_s(boxed("s", self.box_h, Way::Y, handle, None, children))
            }
            Case::Chain => boxed(
                "o",
                100.,
                Way::Y,
                Some(&self.outer),
                None,
                vec![
                    block(Some("o-top"), 200., 20.),
                    wrap_s(boxed("s", 60., Way::Y, handle, None, vec![top(200., 200.)])),
                    block(None, 200., 600.),
                ],
            ),
            Case::Reveal => boxed(
                "o",
                100.,
                Way::Y,
                Some(&self.outer),
                None,
                vec![
                    block(Some("o-top"), 200., 150.),
                    wrap_s(boxed("s", 100., Way::Y, None, None, vec![top(200., 1200.)])),
                    block(None, 200., 150.),
                ],
            ),
            Case::Siblings => {
                let sibling = |id: &'static str, wrap: &FocusHandle, handle: &ScrollHandle| {
                    let top = if id == "a" { "a-top" } else { "b-top" };
                    let inside = vec![block(Some(top), 200., 1200.)];
                    Page::wrap(wrap, boxed(id, 100., Way::Y, Some(handle), None, inside))
                };
                boxed(
                    "o",
                    300.,
                    Way::Y,
                    Some(&self.outer),
                    None,
                    vec![
                        block(Some("o-top"), 200., 20.),
                        sibling("a", &self.wrap_a, &self.a),
                        block(Some("gap"), 200., 40.),
                        sibling("b", &self.wrap_b, &self.b),
                        block(None, 200., 600.),
                    ],
                )
            }
            Case::Name => {
                let d = div()
                    .id("s")
                    .flex_none()
                    .w(px(200.))
                    .h(px(100.))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .when(self.label, |d| d.aria_label("Log"))
                    .child(div().child("First   ").child(div().child("line")))
                    .child(block(None, 180., 600.))
                    .child(div().id("last").child(self.last.clone()));
                wrap_s(d.a11y().keyboard_scroll(ThemeName::Dark).into_any_element())
            }
            Case::NamePre => s(
                Way::Y,
                vec![
                    div().child(tab_text("a\n  b   c\n\nd")).into_any_element(),
                    block(None, 180., 600.),
                ],
            ),
            Case::NameBlocks => s(
                Way::Y,
                (0..self.lines)
                    .map(|i| div().child(format!("line{i}")).into_any_element())
                    .chain([block(None, 180., 600.)])
                    .collect(),
            ),
        }
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .child(Page::button("before", &self.before).a11y())
            .child(self.body())
            .child(Page::button("after", &self.after).a11y())
            .when(self.case == Case::Siblings, |d| {
                d.child(block(Some("pad"), 200., 40.))
            })
    }
}

struct Ui {
    page: Entity<Page>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(app: &mut TestAppContext, set: impl FnOnce(&mut Page)) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (handle, page) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let stop = |cx: &mut Context<Page>| cx.focus_handle().tab_stop(true);
                    let mut page = Page {
                        focus: cx.focus_handle(),
                        before: stop(cx),
                        after: stop(cx),
                        inner: stop(cx),
                        minus1: cx.focus_handle(),
                        field: cx.new(|cx| InputState::new(window, cx)),
                        case: Case::Overflow,
                        filler: 1200.,
                        box_h: 100.,
                        added: false,
                        s: ScrollHandle::new(),
                        area: false,
                        outer: ScrollHandle::new(),
                        wrap_s: cx.focus_handle(),
                        wrap_inner: cx.focus_handle(),
                        wrap_a: cx.focus_handle(),
                        wrap_b: cx.focus_handle(),
                        a: ScrollHandle::new(),
                        b: ScrollHandle::new(),
                        last: "Last line".into(),
                        label: false,
                        lines: 0,
                        _lost: None,
                    };
                    page._lost = Some(cx.on_focus_lost(window, |page: &mut Page, window, cx| {
                        window.focus(&page.focus, cx);
                    }));
                    set(&mut page);
                    page
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(600.), px(400.)));
    let mut ui = Ui { page, cx };
    ui.cx.update(|window, cx| {
        let focus = ui.page.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
    ui.settle();
    ui
}

impl Ui {
    /// Draws the frames a change asks for, a keyboard scroll's whole
    /// motion (U22k2d1m13) first.
    fn settle(&mut self) {
        self.cx.executor().advance_clock(scroller::GLIDE);
        self.frames();
    }

    /// Draws the frames a change asks for at this moment.
    fn frames(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn down(&mut self, key: &str, held: bool) {
        self.down_now(key, held);
        self.settle();
    }

    /// A key's press, with no time for the frames after it.
    fn down_now(&mut self, key: &str, held: bool) {
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke(key),
            is_held: held,
            prefer_character_input: false,
        });
        self.cx.run_until_parked();
    }

    /// Lets `ms` pass and draws the frames.
    fn after_ms(&mut self, ms: u64) {
        self.cx.executor().advance_clock(Duration::from_millis(ms));
        self.frames();
    }

    fn up(&mut self, key: &str) {
        self.cx.simulate_event(KeyUpEvent {
            keystroke: keystroke(key),
        });
        self.settle();
    }

    /// A key's press and release, as a keyboard sends them.
    fn press(&mut self, key: &str) {
        self.down(key, false);
        self.up(key);
    }

    fn set(&mut self, f: impl FnOnce(&mut Page)) {
        self.page.update(&mut self.cx, |page, cx| {
            f(page);
            cx.notify();
        });
        self.settle();
    }

    /// The focus on one of the page's buttons.
    fn focus(&mut self, which: &str) {
        let page = self.page.clone();
        let which = which.to_owned();
        self.cx.update(|window, cx| {
            let p = page.read(cx);
            let handle = match which.as_str() {
                "before" => p.before.clone(),
                "after" => p.after.clone(),
                other => panic!("no button {other}"),
            };
            window.focus(&handle, cx);
        });
        self.settle();
    }

    /// Where `key` takes the focus from the button `from`.
    fn tab_from(&mut self, from: &str, key: &str) -> String {
        self.focus(from);
        self.press(key);
        self.at()
    }

    fn bounds(&mut self, id: &str) -> Option<Bounds<Pixels>> {
        self.cx
            .update(|window, _| probe::find(window, id))
            .and_then(|s| s.bounds)
    }

    /// What holds the focus: a page handle by its name, a keyboard
    /// scroller by the wrapper around it, `none` or `other`.
    fn at(&mut self) -> String {
        let page = self.page.clone();
        self.cx.update(|window, cx| {
            let p = page.read(cx);
            let field = p.field.read(cx).focus_handle(cx);
            let at = if window.focused(cx).is_none() {
                "none"
            } else if p.before.is_focused(window) {
                "before"
            } else if p.after.is_focused(window) {
                "after"
            } else if p.inner.is_focused(window)
                || p.minus1.is_focused(window)
                || field.is_focused(window)
            {
                "inner"
            } else if p.focus.is_focused(window) {
                "page"
            } else if p.wrap_s.is_focused(window) || p.wrap_inner.is_focused(window) {
                "wrapper"
            } else if p.wrap_inner.contains_focused(window, cx) {
                "inner"
            } else if p.wrap_s.contains_focused(window, cx) {
                "s"
            } else {
                "other"
            };
            at.to_owned()
        })
    }

    /// How far `id` is scrolled, across and down (from its `-top` block).
    fn offset(&mut self, id: &str) -> (f32, f32) {
        let b = self.bounds(id).unwrap_or_else(|| panic!("{id} is drawn"));
        let top = self
            .bounds(&format!("{id}-top"))
            .unwrap_or_else(|| panic!("{id}-top is drawn"));
        (
            f32::from(b.left() - top.left()),
            f32::from(b.top() - top.top()),
        )
    }

    fn scroll_to(&mut self, which: &str, x: f32, y: f32) {
        let handle = self.page.read_with(&self.cx, |p, _| match which {
            "s" => p.s.clone(),
            "a" => p.a.clone(),
            "b" => p.b.clone(),
            _ => p.outer.clone(),
        });
        handle.set_offset(point(px(-x), px(-y)));
        self.settle();
    }

    fn node(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} is drawn"))
    }
}

/// The page with `case`, `s` through its own handle.
fn case(app: &mut TestAppContext, case: Case) -> Ui {
    open(app, |p| p.case = case)
}

/// The page with `case`, `s` through the page's handle (`scroll_to`).
fn area(app: &mut TestAppContext, case: Case) -> Ui {
    open(app, |p| {
        p.case = case;
        p.area = true;
    })
}

#[test]
fn tab_and_shift_tab_reach_a_box_as_in_chromium() {
    let rows = fixture("tab");
    assert_eq!(rows.len(), 13);
    for row in rows {
        let (name, forward, back) = (row[1].as_str(), row[2].as_str(), row[3].as_str());
        let (forward, back) = match name {
            // GPUI lays the box out on the device's pixels: 0.02 px of
            // overflow is none at 2x (0.4 px is half a pixel).
            "over002" => ("after", "before"),
            _ => (forward, back),
        };
        let mut app = app();
        let mut ui = case(&mut app, Case::of(name));
        assert_eq!(ui.tab_from("before", "tab"), forward, "{name}: Tab");
        assert_eq!(ui.tab_from("after", "shift-tab"), back, "{name}: Shift-Tab");
    }
}

#[test]
fn bare_button_changes_the_scroller_stop_in_both_directions() {
    let mut app = app();
    let mut ui = case(&mut app, Case::BareButton);
    for (enabled, target) in [(true, "inner"), (false, "s"), (true, "inner")] {
        ui.set(|page| page.inner = page.inner.clone().tab_stop(enabled));
        assert_eq!(ui.tab_from("before", "tab"), target);
        assert_eq!(ui.tab_from("after", "shift-tab"), target);
    }
}

#[test]
fn a_focusable_disabled_control_inside_still_takes_tab() {
    // `aria-disabled`: still focusable, so Tab reaches it, and the box is
    // no stop.
    let mut app = app();
    let mut ui = case(&mut app, Case::AriaDisabled);
    assert_eq!(ui.tab_from("before", "tab"), "inner");
    assert_eq!(ui.tab_from("after", "shift-tab"), "inner");
}

#[test]
fn a_box_that_is_a_stop_is_a_group_node_with_the_focus_action() {
    let mut app = app();
    let mut ui = case(&mut app, Case::Overflow);
    let node = ui.node("s");
    assert_eq!(node.role(), Some(Role::Group));
    assert!(node.focusable());
    assert!(!node.clickable());

    // One that fits is no node of its own, as before.
    let mut ui = case(&mut app, Case::Fits);
    let node = ui.node("s");
    assert_eq!(node.role(), None);
    assert!(!node.focusable());

    // One with a role keeps it.
    let mut ui = case(&mut app, Case::Named);
    let node = ui.node("s");
    assert_eq!(node.role(), Some(Role::Document));
    assert!(node.focusable());
    assert_eq!(ui.tab_from("before", "tab"), "s");
}

#[test]
fn every_measured_key_scrolls_a_focused_box_as_in_chromium() {
    let rows = fixture("key");
    for (name, start) in [("both", (200., 500.)), ("sideways", (200., 0.))] {
        let mut app = app();
        let mut ui = area(&mut app, Case::of(name));
        let rows: Vec<_> = rows.iter().filter(|r| r[1] == name).collect();
        assert_eq!(rows.len(), 34, "{name}");
        for row in rows {
            let key = gpui_key(&row[2]);
            let want: (f32, f32) = (row[3].parse().unwrap(), row[4].parse().unwrap());
            assert_eq!(ui.tab_from("before", "tab"), "s", "{name} {key}");
            ui.scroll_to("s", start.0, start.1);
            assert_eq!(ui.offset("s"), start);
            ui.press(&key);
            let (x, y) = ui.offset("s");
            assert_eq!((x - start.0, y - start.1), want, "{name}: {key}");
            assert_eq!(ui.at(), "s", "{name}: {key} keeps the focus");
        }
    }
}

#[test]
fn key_scroll_names_what_each_measured_key_does() {
    for row in fixture("key").iter().filter(|r| r[1] == "both") {
        let key = gpui_key(&row[2]);
        let (dx, dy): (f32, f32) = (row[3].parse().unwrap(), row[4].parse().unwrap());
        let got = scroller::key_scroll(&keystroke(&key));
        assert_eq!(got.is_some(), dx != 0. || dy != 0., "{key}");
        if let Some(got) = got {
            assert_eq!(got.axis == scroller::Axis::X, dx != 0., "{key}");
            assert_eq!(got.forward, dx + dy > 0., "{key}");
        }
    }
}

#[test]
fn page_step_is_chromium_s_for_every_measured_height() {
    let rows = fixture("page");
    assert_eq!(rows.len(), 11);
    for row in rows {
        let (h, step): (f32, f32) = (row[1].parse().unwrap(), row[3].parse().unwrap());
        assert_eq!(scroller::page_step(px(h)), px(step), "a box {h} px tall");
    }
}

#[test]
fn page_down_scrolls_a_drawn_box_by_its_page() {
    let mut app = app();
    for row in fixture("page") {
        let (h, step): (f32, f32) = (row[1].parse().unwrap(), row[3].parse().unwrap());
        let mut ui = open(&mut app, |p| {
            p.case = Case::Live;
            p.area = true;
            p.box_h = h;
            p.filler = 5000.;
        });
        assert_eq!(ui.tab_from("before", "tab"), "s", "{h}");
        let drawn = f32::from(ui.bounds("s").unwrap().size.height);
        let scale = ui.cx.update(|window, _| window.scale_factor());
        // GPUI lays the box out on the device's pixels, where Chromium
        // rounds the box to whole CSS pixels: 263.4 px is drawn 263.5 tall
        // at 2x, whose page is 263.5's (231), not 263's (230).
        let (drawn_h, step) = if h == 263.4 && scale == 2. {
            (263.5, 231.)
        } else {
            (h, step)
        };
        assert_eq!(drawn, drawn_h, "a box {h} px tall at {scale}x");
        ui.press("pagedown");
        assert_eq!(ui.offset("s"), (0., step), "a box {h} px tall");
    }
}

#[test]
fn a_held_key_scrolls_on_every_repeat() {
    let mut app = app();
    let mut ui = area(&mut app, Case::Overflow);
    assert_eq!(ui.tab_from("before", "tab"), "s");
    ui.down("down", false);
    ui.down("down", true);
    ui.down("down", true);
    ui.up("down");
    assert_eq!(ui.offset("s"), (0., 120.));
}

#[test]
fn a_key_the_box_can_t_take_goes_on_to_the_area_around_it() {
    let rows = fixture("chain");
    assert_eq!(rows.len(), 5);
    for row in rows {
        let name = row[1].as_str();
        let (key, inner_at, outer_at) = match name {
            "end-down" => ("down", 140., 0.),
            "near-end-down" => ("down", 130., 0.),
            "end-pagedown" => ("pagedown", 140., 0.),
            "end-end" => ("end", 140., 0.),
            "top-up" => ("up", 0., 300.),
            other => panic!("no chain {other}"),
        };
        let want: (f32, f32) = (row[3].parse().unwrap(), row[4].parse().unwrap());
        let mut app = app();
        let mut ui = area(&mut app, Case::Chain);
        assert_eq!(ui.tab_from("before", "tab"), "s", "{name}: the inner box");
        ui.scroll_to("o", 0., outer_at);
        ui.scroll_to("s", 0., inner_at);
        ui.press(key);
        let (_, inner) = ui.offset("s");
        let (_, outer) = ui.offset("o");
        assert_eq!((inner - inner_at, outer - outer_at), want, "{name}");
        assert_eq!(ui.at(), row[2], "{name}: the focus stays");
    }
}

#[test]
fn a_box_that_holds_a_stop_is_none_and_its_keys_are_off() {
    // The outer box of `Chain` overflows but holds the inner one.
    let mut app = app();
    let mut ui = area(&mut app, Case::Chain);
    assert_eq!(ui.node("o").role(), None);
    assert_eq!(ui.tab_from("before", "tab"), "s");
    assert_eq!(ui.tab_from("before", "tab"), "s", "never the outer box");
    assert_eq!(ui.tab_from("after", "shift-tab"), "s");
}

#[test]
fn tab_shows_a_box_below_the_fold_of_the_area_around_it() {
    let mut app = app();
    let mut ui = area(&mut app, Case::Reveal);
    assert_eq!(ui.offset("o"), (0., 0.));
    assert_eq!(ui.tab_from("before", "tab"), "s");
    // 150..250 in a 100 px area: its end to the area's end.
    assert_eq!(ui.offset("o"), (0., 150.));
}

#[test]
fn a_click_leaves_the_box_unfocused_and_its_keys_scroll_it() {
    let mut app = app();
    let mut ui = case(&mut app, Case::Overflow);
    // A click in it doesn't focus it: the focus goes on to the focusable
    // element around it (here the wrapper the test tracks, in the app the
    // page's root; Chromium's body), and the keys then scroll it (U22k2d1m11).
    let click = fixture("click");
    assert_eq!(click[0][1..], ["body", "40"]);
    ui.focus("before");
    let b = ui.bounds("s").unwrap();
    ui.cx.simulate_click(b.center(), Modifiers::none());
    ui.settle();
    assert_eq!(ui.at(), "wrapper");
    assert_eq!(ui.offset("s"), (0., 0.));
    ui.press("down");
    assert_eq!(ui.offset("s"), (0., 40.));
}

#[test]
fn the_box_stops_being_a_stop_when_it_fits_or_gains_a_control() {
    let live: Vec<(String, String)> = fixture("live")
        .into_iter()
        .map(|r| (r[1].clone(), r[2].clone()))
        .collect();
    let want = |step: &str| {
        let got = &live.iter().find(|(s, _)| s == step).unwrap().1;
        // The page's root takes the focus back, as the shell's does.
        if got == "body" {
            "page".to_owned()
        } else {
            got.clone()
        }
    };
    let mut app = app();
    let mut ui = case(&mut app, Case::Live);
    assert_eq!(ui.tab_from("before", "tab"), want("overflows"));

    ui.set(|p| p.filler = 60.);
    assert_eq!(ui.at(), want("shrunk-while-focused"));
    assert_eq!(ui.tab_from("before", "tab"), want("shrunk"));

    ui.set(|p| p.filler = 1200.);
    assert_eq!(ui.tab_from("before", "tab"), want("grown"));

    ui.set(|p| p.box_h = 2000.);
    assert_eq!(ui.tab_from("before", "tab"), want("box-grown"));

    ui.set(|p| {
        p.box_h = 100.;
        p.added = true;
    });
    assert_eq!(ui.tab_from("before", "tab"), want("button-added"));
}

#[test]
fn chromium_s_ring_and_node_are_recorded() {
    // What the port maps them to: the toolkit's ring (`Ring`), drawn on a
    // keyboard focus only (`focus_visible`), and a node with no name.
    assert_eq!(fixture("focus-visible")[0][1], "true");
    let ax = fixture("ax");
    assert_eq!(ax[0][1..], ["unfocused", "generic", "-"]);
    assert_eq!(ax[1][1..], ["focused", "generic", "hello world"]);
}

#[test]
fn chromium_names_a_scroller_from_live_contents_only_while_focused() {
    // Includes the line below the fold, excludes aria-hidden text and
    // collapses whitespace. An explicit label survives both blur and edits.
    let rows: Vec<_> = fixture("name")
        .into_iter()
        .filter(|r| r[1] == "contents" || r[1] == "label")
        .collect();
    let states = [
        ("before", "-"),
        ("focused", "First line Last line"),
        ("edited", "First line Updated"),
        ("blurred", "-"),
        ("refocused", "First line Updated"),
    ];
    assert_eq!(rows.len(), 2 * states.len());
    let (contents, labeled) = rows.split_at(states.len());
    for (i, (state, name)) in states.into_iter().enumerate() {
        assert_eq!(contents[i][1..], ["contents", state, "generic", name]);
        assert_eq!(labeled[i][1..], ["label", state, "generic", "Log"]);
    }
}

/// The ring as drawn, read back from gpui's headless Metal renderer (as
/// `ring_pixels`): a keyboard focus draws the toolkit's inset ring along
/// the inside of the box's edge; a click's focus draws none. Skipped
/// without Metal.
mod drawn {
    use std::sync::Arc;

    use claudius_a11y::{A11yExt as _, Pressable as _, Ring, Role};
    use claudius_gpui_theme::{ThemeName, hsla, icons::IconAssets};
    use claudius_theme::Theme as Tokens;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, FocusHandle, HeadlessAppContext, Hsla,
        InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
        MouseButton, MouseDownEvent, MouseUpEvent, ParentElement as _, PlatformInput, Render,
        StatefulInteractiveElement as _, Styled as _, Window, WindowBounds, WindowOptions, div,
        point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const THEME: ThemeName = ThemeName::Dark;
    /// The box: left, top, width, height, in window pixels.
    const BOX: (f32, f32, f32, f32) = (20., 60., 100., 60.);
    const WINDOW: (f32, f32) = (160., 140.);

    struct Stage {
        focus: FocusHandle,
    }

    impl Render for Stage {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .track_focus(&self.focus)
                .size_full()
                .relative()
                .bg(hsla(Tokens::of(THEME).palette.background))
                .child(
                    div()
                        .id("before")
                        .absolute()
                        .left(px(20.))
                        .top(px(20.))
                        .w(px(60.))
                        .h(px(24.))
                        .pressable(Role::Button, "Before", THEME),
                )
                .child(
                    div()
                        .id("s")
                        .absolute()
                        .left(px(BOX.0))
                        .top(px(BOX.1))
                        .w(px(BOX.2))
                        .h(px(BOX.3))
                        .overflow_y_scroll()
                        .child(div().w(px(BOX.2)).h(px(400.)))
                        .a11y()
                        .keyboard_scroll(THEME),
                )
        }
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .expect("the window");
        }
        cx.run_until_parked();
    }

    fn send(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, events: Vec<PlatformInput>) {
        cx.update_window(handle, |_, window, cx| {
            for event in events {
                window.dispatch_event(event, cx);
            }
        })
        .expect("the window");
        draw(cx, handle);
    }

    /// The frame after two Tabs (the button, then the box) or a click in
    /// the box, as RGB rows, and the pixels per window pixel.
    fn frame(click: bool) -> (Vec<u8>, usize, f32) {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(THEME, cx);
        });
        let (handle, stage) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(WINDOW.0), px(WINDOW.1)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |_, cx| {
                        cx.new(|cx| Stage {
                            focus: cx.focus_handle(),
                        })
                    },
                )
            })
            .expect("the window");
        cx.update_window(handle, |_, window, cx| {
            let focus = stage.read(cx).focus.clone();
            window.focus(&focus, cx);
        })
        .expect("the window");
        draw(&mut cx, handle);
        if click {
            let at = point(px(BOX.0 + BOX.2 / 2.), px(BOX.1 + BOX.3 / 2.));
            send(
                &mut cx,
                handle,
                vec![
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: at,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: at,
                        modifiers: Modifiers::none(),
                        click_count: 1,
                    }),
                ],
            );
        } else {
            for _ in 0..2 {
                let keystroke = Keystroke::parse("tab").expect("a key");
                send(
                    &mut cx,
                    handle,
                    vec![
                        PlatformInput::KeyDown(KeyDownEvent {
                            keystroke: keystroke.clone(),
                            is_held: false,
                            prefer_character_input: false,
                        }),
                        PlatformInput::KeyUp(KeyUpEvent { keystroke }),
                    ],
                );
            }
        }
        let image = cx.capture_screenshot(handle).expect("a screenshot");
        let width = image.width() as usize;
        (image.into_raw(), width, width as f32 / WINDOW.0)
    }

    /// The pixel at window position (`x`, `y`): the middle of it.
    fn at(f: &(Vec<u8>, usize, f32), x: f32, y: f32) -> [u8; 3] {
        let (raw, width, scale) = f;
        let p = |v: f32| ((v + 0.5) * scale) as usize;
        let i = (p(y) * width + p(x)) * 4;
        [raw[i], raw[i + 1], raw[i + 2]]
    }

    fn rgb(c: Hsla) -> [u8; 3] {
        let c = gpui::Rgba::from(c);
        let byte = |v: f32| (v * 255.).round() as u8;
        [byte(c.r), byte(c.g), byte(c.b)]
    }

    #[track_caller]
    fn assert_color(got: [u8; 3], want: Hsla, what: &str) {
        let want = rgb(want);
        let off = got
            .iter()
            .zip(want)
            .map(|(g, w)| g.abs_diff(w))
            .max()
            .unwrap_or(0);
        assert!(off <= 3, "{what}: drew {got:?}, not {want:?}");
    }

    fn metal() -> bool {
        match MetalHeadlessRenderer::new() {
            Ok(_) => true,
            Err(e) => {
                // GF817: CI can ask for the pixels.
                let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
                assert!(!required, "no Metal renderer: {e}");
                eprintln!("no Metal renderer ({e}): skipped");
                false
            }
        }
    }

    #[test]
    fn tab_draws_the_inset_ring_on_the_box_a_click_none() {
        if !metal() {
            return;
        }
        let (accent, surface) = (
            Ring::of(THEME).color,
            hsla(Tokens::of(THEME).palette.background),
        );
        let (left, top, w, h) = BOX;
        let (mid_x, mid_y) = (left + w / 2., top + h / 2.);
        let tab = frame(false);
        for (what, x, y) in [
            ("left", left, mid_y),
            ("top", mid_x, top),
            ("right", left + w - 1., mid_y),
            ("bottom", mid_x, top + h - 1.),
        ] {
            assert_color(at(&tab, x, y), accent, &format!("{what}: first pixel in"));
        }
        assert_color(at(&tab, left + 1., mid_y), accent, "left: second pixel in");
        assert_color(at(&tab, left + 3., mid_y), surface, "left: third pixel in");
        assert_color(at(&tab, left - 1., mid_y), surface, "left: outside");

        let click = frame(true);
        for (what, x, y) in [("left", left, mid_y), ("top", mid_x, top)] {
            assert_color(at(&click, x, y), surface, &format!("{what}: no ring"));
        }
    }
}

/// A frame that finds the box otherwise than it was built asks for the
/// next one itself: with no forced redraw, the box that just began to
/// overflow is a stop by the next Tab.
#[test]
fn a_box_that_begins_to_overflow_is_a_stop_by_the_next_key() {
    let mut app = app();
    let mut ui = open(&mut app, |p| {
        p.case = Case::Live;
        p.filler = 60.;
    });
    assert_eq!(ui.tab_from("before", "tab"), "after");
    ui.focus("before");
    // The page's own redraw only (no `settle`).
    ui.page.update(&mut ui.cx, |p, cx| {
        p.filler = 1200.;
        cx.notify();
    });
    ui.cx.run_until_parked();
    let tab = keystroke("tab");
    ui.cx.simulate_event(KeyDownEvent {
        keystroke: tab.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    ui.cx.simulate_event(KeyUpEvent { keystroke: tab });
    ui.cx.run_until_parked();
    assert_eq!(ui.at(), "s");
}

// ---- U22k2d1m10: the name from contents ------------------------------------

/// The box's name as its node has it.
fn name(ui: &mut Ui) -> Option<String> {
    ui.node("s").name().map(str::to_owned)
}

/// While it holds the focus, a box with no label or role of its own is
/// named by the text inside it, the lines below its fold too, as it is now
/// (an edit shows); unfocused it has no name; a label is its name always.
/// GPUI has no `aria-hidden`, so the native page leaves the hidden line out.
#[test]
fn a_focused_box_is_named_by_its_contents_as_in_chromium() {
    let rows: Vec<_> = fixture("name")
        .into_iter()
        .filter(|r| r[1] == "contents" || r[1] == "label")
        .collect();
    for (kind, label) in [("contents", false), ("label", true)] {
        let want = |state: &str| {
            let row = rows
                .iter()
                .find(|r| r[1] == kind && r[2] == state)
                .unwrap_or_else(|| panic!("{kind} {state}"));
            (row[4] != "-").then(|| row[4].clone())
        };
        let mut app = app();
        let mut ui = open(&mut app, |p| {
            p.case = Case::Name;
            p.label = label;
        });
        ui.focus("before");
        assert_eq!(name(&mut ui), want("before"), "{kind}: before");
        ui.press("tab");
        assert_eq!(ui.at(), "s");
        assert_eq!(name(&mut ui), want("focused"), "{kind}: focused");
        ui.set(|p| p.last = "Updated".into());
        assert_eq!(name(&mut ui), want("edited"), "{kind}: edited");
        ui.press("tab");
        assert_eq!(ui.at(), "after");
        assert_eq!(name(&mut ui), want("blurred"), "{kind}: blurred");
        ui.press("shift-tab");
        assert_eq!(ui.at(), "s");
        assert_eq!(name(&mut ui), want("refocused"), "{kind}: refocused");
    }
}

/// White space in a `pre` (the theme's `tab_text`, an element of its own
/// that reports its text) is collapsed; blocks are apart; the name takes
/// what Chromium's does of a long list of lines.
#[test]
fn a_name_from_contents_collapses_white_space_and_stops_where_chromium_s_does() {
    let rows = fixture("name");
    let focused = |kind: &str| {
        rows.iter()
            .find(|r| r[1] == kind && r[2] == "focused")
            .unwrap_or_else(|| panic!("{kind}"))[4]
            .clone()
    };
    let mut app = app();
    let mut ui = case(&mut app, Case::NamePre);
    assert_eq!(ui.tab_from("before", "tab"), "s");
    assert_eq!(name(&mut ui).as_deref(), Some(focused("pre").as_str()));

    let cap: usize = fixture("name-cap")[0][2].parse().unwrap();
    assert_eq!(cap, scroller::NAME_PIECES);
    let mut ui = open(&mut app, |p| {
        p.case = Case::NameBlocks;
        p.lines = 2;
    });
    // "foo" / "bar" are `line0` / `line1` here.
    assert_eq!(focused("blocks"), "foo bar");
    assert_eq!(ui.tab_from("before", "tab"), "s");
    assert_eq!(name(&mut ui).as_deref(), Some("line0 line1"));
    let mut ui = open(&mut app, |p| {
        p.case = Case::NameBlocks;
        p.lines = 2000;
    });
    assert_eq!(ui.tab_from("before", "tab"), "s");
    let got = name(&mut ui).unwrap();
    assert_eq!(got.split(' ').count(), cap);
    assert!(got.ends_with(&format!("line{}", cap - 1)), "{got}");
}

// ---- U22k2d1m11: where the keys go after a click ---------------------------

impl Ui {
    /// What has the focus on the `Siblings` page, in the fixture's terms:
    /// `body` for the page or a wrapper around a box (what a click in a
    /// box focuses), else the box or button.
    fn press_at(&mut self) -> String {
        let page = self.page.clone();
        self.cx.update(|window, cx| {
            let p = page.read(cx);
            let at = if window.focused(cx).is_none()
                || p.focus.is_focused(window)
                || p.wrap_a.is_focused(window)
                || p.wrap_b.is_focused(window)
            {
                "body"
            } else if p.before.is_focused(window) {
                "before"
            } else if p.after.is_focused(window) {
                "after"
            } else if p.wrap_a.contains_focused(window, cx) {
                "a"
            } else if p.wrap_b.contains_focused(window, cx) {
                "b"
            } else {
                "other"
            };
            at.to_owned()
        })
    }

    /// The middle of the element `id`.
    fn middle(&mut self, id: &str) -> gpui::Point<Pixels> {
        self.bounds(id)
            .unwrap_or_else(|| panic!("{id} is drawn"))
            .center()
    }

    fn mouse(&mut self, button: MouseButton, from: &str, to: Option<gpui::Point<Pixels>>) {
        let at = self.middle(from);
        let modifiers = Modifiers::none();
        self.cx.simulate_event(MouseDownEvent {
            button,
            position: at,
            modifiers,
            click_count: 1,
            first_mouse: false,
        });
        let up = to.unwrap_or(at);
        if to.is_some() {
            self.cx.simulate_event(MouseMoveEvent {
                position: up,
                pressed_button: Some(button),
                modifiers,
            });
        }
        self.cx.simulate_event(MouseUpEvent {
            button,
            position: up,
            modifiers,
            click_count: 1,
        });
        self.settle();
    }

    /// One of the fixture's `press` actions.
    fn act(&mut self, action: &str) {
        let (verb, arg) = action.split_once(':').unwrap_or((action, ""));
        match verb {
            "focus" => self.focus(arg),
            "blur" => {
                self.cx.update(|window, cx| window.blur(cx));
                self.settle();
            }
            "key" => self.press(&gpui_key(arg)),
            "end" => self.scroll_to(arg, 0., 1100.),
            "click" => self.mouse(MouseButton::Left, arg, None),
            "rclick" => self.mouse(MouseButton::Right, arg, None),
            "drag" => {
                let away = self.middle(arg) + point(px(300.), px(0.));
                self.mouse(MouseButton::Left, arg, Some(away));
            }
            other => panic!("no action {other}"),
        }
    }
}

/// Chromium's last-click contract, replayed step by step on two sibling
/// boxes in a scroller: a click in a box (from anywhere, also from the box
/// itself, with either button, or a press dragged out of it) leaves the
/// focus on the body and sends the keys nothing takes to that box, while
/// no Tab stop has the focus; Tab goes on from just after the box and
/// Shift-Tab to it; a click between the boxes sends them to the scroller
/// around them, one outside every scroller to none.
#[test]
fn the_keys_follow_the_last_click_as_in_chromium() {
    let rows = fixture("press");
    assert_eq!(rows.len(), 40);
    let mut runs: Vec<&str> = rows.iter().map(|r| r[1].as_str()).collect();
    runs.dedup();
    for run in runs {
        let mut app = app();
        let mut ui = case(&mut app, Case::Siblings);
        for row in rows.iter().filter(|r| r[1] == run) {
            let (step, action) = (&row[2], row[3].as_str());
            ui.act(action);
            let want = match (run, step.as_str()) {
                // GPUI knows no place in the Tab order for a click outside
                // every Tab stop: Tab goes on from the page's root (its first
                // stop), Shift-Tab from its end. Chromium starts from the
                // clicked node, between the boxes.
                ("gap", "4") => "before",
                ("gap-back", "2") => "after",
                _ => row[4].as_str(),
            };
            let (_, a) = ui.offset("a");
            let (_, b) = ui.offset("b");
            let (_, o) = ui.offset("o");
            let got = [a, b, o].map(|v| v.to_string());
            assert_eq!(ui.press_at(), want, "{run} {step} {action}: focus");
            assert_eq!(got, [&*row[5], &*row[6], &*row[7]], "{run} {step} {action}");
        }
    }
}

// ---- U22k2d1m13: how a keyboard scroll moves --------------------------------

/// A key's scroll eases out over Chromium's duration, the same for any
/// distance, from the frame after the key: half way at half the time.
#[test]
fn a_key_eases_its_scroll_over_chromium_s_duration() {
    let rows = fixture("smooth");
    let durations: Vec<_> = rows.iter().filter(|r| r[1] == "duration").collect();
    assert_eq!(durations.len(), 3);
    let mut app = app();
    for row in durations {
        let (key, far, ms): (&str, f32, u64) =
            (&row[2], row[3].parse().unwrap(), row[4].parse().unwrap());
        assert_eq!(scroller::GLIDE, Duration::from_millis(ms), "{key}");
        let (h, content) = match key {
            "ArrowDown" => (200., 5000.),
            "PageDown" => (600., 5000.),
            _ => (200., 1000.),
        };
        let mut ui = open(&mut app, |p| {
            p.case = Case::Live;
            p.area = true;
            p.box_h = h;
            p.filler = content;
        });
        ui.cx.simulate_resize(size(px(600.), px(800.)));
        ui.settle();
        assert_eq!(ui.tab_from("before", "tab"), "s", "{key}");
        ui.down_now(&gpui_key(key), false);
        ui.frames();
        assert_eq!(ui.offset("s"), (0., 0.), "{key}: not yet");
        // Ten frames 15 ms apart (the layout lands on device pixels).
        let mut seen = vec![];
        for i in 1..=10u64 {
            ui.after_ms(ms / 10);
            let y = ui.offset("s").1;
            let want = far * scroller::ease(i as f32 / 10., 0.);
            assert!((y - want).abs() <= 0.5, "{key}: {y} at {}0%, not {want}", i);
            seen.push(y);
        }
        assert_eq!(seen[4], far / 2., "{key}: half way at half the time");
        assert_eq!(ui.offset("s"), (0., far), "{key}: there");
        ui.up(&gpui_key(key));
    }
}

/// Keys pressed at once add up, from where the scroll is going, up to the
/// box's end.
#[test]
fn keys_pressed_at_once_add_up_to_a_clamped_destination() {
    let rows = fixture("smooth");
    let repeats: Vec<_> = rows.iter().filter(|r| r[1] == "repeat").collect();
    assert_eq!(repeats.len(), 2);
    let mut app = app();
    for row in repeats {
        let (keys, range, want): (usize, f32, f32) = (
            row[2].parse().unwrap(),
            row[3].parse().unwrap(),
            row[4].parse().unwrap(),
        );
        let mut ui = open(&mut app, |p| {
            p.case = Case::Live;
            p.area = true;
            p.box_h = 200.;
            p.filler = 200. + range;
        });
        assert_eq!(ui.tab_from("before", "tab"), "s");
        for i in 0..keys {
            ui.down_now("down", i > 0);
        }
        ui.up("down");
        assert_eq!(ui.offset("s"), (0., want), "{keys} keys, {range} px");
    }
}

/// A key on a box going to its end goes on to the scroller around it, as
/// Chromium chains from where the box's scroll is going.
#[test]
fn keys_at_once_go_on_from_where_the_box_is_going() {
    let row = fixture("smooth")
        .into_iter()
        .find(|r| r[1] == "chain")
        .unwrap();
    let (keys, inner, outer): (usize, f32, f32) = (
        row[2].parse().unwrap(),
        row[3].parse().unwrap(),
        row[4].parse().unwrap(),
    );
    let mut app = app();
    let mut ui = area(&mut app, Case::Chain);
    assert_eq!(ui.tab_from("before", "tab"), "s");
    ui.scroll_to("s", 0., 130.);
    for i in 0..keys {
        ui.down_now("down", i > 0);
    }
    ui.up("down");
    assert_eq!(ui.offset("s"), (0., 130. + inner));
    assert_eq!(ui.offset("o"), (0., outer));
}

/// A key while the box scrolls starts a new ease from where it is, at the
/// speed it has: it never jumps or goes back, and gets there.
#[test]
fn a_key_during_a_scroll_keeps_moving_smoothly() {
    let mut app = app();
    let mut ui = area(&mut app, Case::Overflow);
    assert_eq!(ui.tab_from("before", "tab"), "s");
    ui.down_now("down", false);
    ui.frames();
    let mut seen = vec![ui.offset("s").1];
    for _ in 0..3 {
        ui.after_ms(25);
        seen.push(ui.offset("s").1);
    }
    let before = *seen.last().unwrap();
    ui.down_now("down", true);
    ui.frames();
    assert_eq!(ui.offset("s").1, before, "no jump on the key");
    for _ in 0..8 {
        ui.after_ms(25);
        seen.push(ui.offset("s").1);
    }
    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
    // Still moving right after the key: it kept its speed.
    assert!(seen[5] > before, "{seen:?}");
    assert_eq!(*seen.last().unwrap(), 80.);
}

/// Anything else moving the box (the wheel, Tab's reveal, the page) ends
/// its keyboard scroll where that put it.
#[test]
fn moving_the_box_otherwise_ends_its_keyboard_scroll() {
    let mut app = app();
    let mut ui = area(&mut app, Case::Overflow);
    assert_eq!(ui.tab_from("before", "tab"), "s");
    ui.down_now("pagedown", false);
    ui.after_ms(40);
    let handle = ui.page.read_with(&ui.cx, |p, _| p.s.clone());
    handle.set_offset(point(px(0.), px(-300.)));
    ui.after_ms(40);
    assert_eq!(ui.offset("s"), (0., 300.));
    ui.settle();
    assert_eq!(ui.offset("s"), (0., 300.));
}
