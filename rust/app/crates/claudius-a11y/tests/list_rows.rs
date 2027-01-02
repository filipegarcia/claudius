//! A virtual list the keyboard can use (GF627, GF614): a field keeps the
//! focus while its row is scrolled away, Tab goes on past the rows on screen
//! and shows what it focuses, and the four keys scroll the list.
//! macOS (the CoreText text system, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::{A11yExt as _, ListRows, Pressable as _, Role};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, ListAlignment, ListOffset, ListState, Modifiers,
    ParentElement as _, Render, Styled as _, TestAppContext, TestDispatcher, VisualTestContext,
    Window, WindowOptions, div, list, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::component::input::{Input, InputState};

const ROWS: usize = 40;
/// Two rows and a half of the list's 250 px.
const ROW_H: f32 = 100.;

struct Page {
    focus: FocusHandle,
    rows: ListRows,
    field: Entity<InputState>,
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rows.follow_focus(window, cx);
        div()
            .id("page")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|p, ev, window, cx| {
                if p.rows.scroll_key(ev, window) {
                    cx.notify();
                }
            }))
            .w(px(400.))
            .h(px(250.))
            .child(
                list(
                    self.rows.state().clone(),
                    cx.processor(|p: &mut Page, ix, _, _| {
                        let row = div().h(px(ROW_H)).w_full().child(
                            div()
                                .id(("row", ix))
                                .debug_selector(move || format!("row-{ix}"))
                                .size(px(30.))
                                .pressable(Role::Button, format!("Row {ix}"), ThemeName::Dark)
                                .a11y(),
                        );
                        let row = match ix {
                            0 => row.child(Input::new(&p.field)),
                            _ => row,
                        };
                        p.rows.row(ix, row).into_any_element()
                    }),
                )
                .size_full(),
            )
    }
}

struct Ui {
    page: Entity<Page>,
    cx: VisualTestContext,
}

impl Ui {
    fn open(app: &mut TestAppContext) -> Ui {
        let (handle, page) = app
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| {
                        let list = ListState::new(0, ListAlignment::Top, px(200.));
                        let mut rows = ListRows::new(list);
                        rows.reset(ROWS, cx);
                        Page {
                            focus: cx.focus_handle(),
                            rows,
                            field: cx.new(|cx| InputState::new(window, cx)),
                        }
                    })
                })
            })
            .unwrap();
        let mut ui = Ui {
            page,
            cx: VisualTestContext::from_window(handle, app),
        };
        ui.cx.simulate_resize(size(px(400.), px(250.)));
        let focus = ui.page.read_with(&ui.cx, |p, _| p.focus.clone());
        ui.cx.update(|window, cx| focus.focus(window, cx));
        ui.settle();
        ui
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
    }

    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.settle();
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    /// How far down the list is, its rows being all as tall.
    fn at(&mut self) -> f32 {
        let top = self
            .page
            .read_with(&self.cx, |p, _| p.rows.logical_scroll_top());
        top.item_ix as f32 * ROW_H + f32::from(top.offset_in_item)
    }

    fn scroll_to(&mut self, item_ix: usize) {
        self.page.update(&mut self.cx, |p, cx| {
            p.rows.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
            cx.notify();
        });
        self.settle();
    }

    fn shown(&mut self, row: usize) -> bool {
        let name: &'static str = Box::leak(format!("row-{row}").into_boxed_str());
        self.cx
            .debug_bounds(name)
            .is_some_and(|b| b.top() >= px(0.) && b.bottom() <= px(250.))
    }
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

#[test]
fn a_field_scrolled_away_still_takes_what_is_typed() {
    let mut app = app();
    let mut ui = Ui::open(&mut app);
    let field = ui.page.read_with(&ui.cx, |p, _| p.field.clone());
    ui.cx
        .update(|window, cx| field.update(cx, |f, cx| f.focus(window, cx)));
    ui.settle();
    ui.scroll_to(20);
    assert_eq!(ui.at(), 2000.);
    ui.cx.simulate_keystrokes("h i");
    ui.settle();
    assert_eq!(ui.at(), 2000., "typing leaves the list where it is");
    ui.scroll_to(0);
    assert_eq!(field.read_with(&ui.cx, |f, _| f.value().to_string()), "hi");
    // The field has Home and End for itself.
    ui.scroll_to(5);
    ui.press("home");
    assert_eq!(ui.at(), 500.);
}

#[test]
fn the_page_keys_scroll_the_list_and_tab_goes_on_past_the_rows_on_screen() {
    let mut app = app();
    let mut ui = Ui::open(&mut app);
    ui.press("end");
    assert_eq!(ui.at(), ROWS as f32 * ROW_H - 250.);
    ui.press("home");
    assert_eq!(ui.at(), 0.);
    ui.press("pagedown");
    assert_eq!(ui.at(), 218.);
    ui.press("pageup");
    assert_eq!(ui.at(), 0.);
    ui.cx.simulate_modifiers_change(Modifiers::none());

    // Ten rows on, three screens down.
    ui.scroll_to(10);
    for row in 10..22 {
        ui.press("tab");
        assert!(ui.shown(row), "row {row} at {}", ui.at());
    }
    for row in (5..21).rev() {
        ui.press("shift-tab");
        assert!(ui.shown(row), "back at row {row}, {}", ui.at());
    }
}
