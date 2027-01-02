//! What a connected screen reader finds and does in a window (GF920, GF925,
//! GF926, GF934): the nodes of a view that isn't drawn anew, one node per
//! list row however often the list lays it out, "scroll into view", and the
//! list's rows next to the shown ones, by which it walks the whole list.
//! Only `cx.notify` and the clock draw here, never a forced refresh.

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::tree::Tree;
use claudius_a11y::{FocusScroll as _, Pressable as _, Role};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Entity, FollowMode, InteractiveElement as _, IntoElement,
    ListAlignment, ListOffset, ListState, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, canvas, div, list, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::accesskit::{Action, ActionRequest, TreeId};

/// A pane drawn as the app's right rail is: kept until it changes itself.
struct Rail(Rc<Cell<usize>>);

impl Render for Rail {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.set(self.0.get() + 1);
        div()
            .id("rail")
            .size_full()
            .pressable(Role::Button, "In the rail", ThemeName::Dark)
    }
}

struct Page {
    rail: Entity<Rail>,
    typed: usize,
    rows: ListState,
    heights: Vec<f32>,
    /// The scroll area in the last row.
    inner: ScrollHandle,
    /// Rows that aren't drawn where they are.
    ghosts: std::ops::Range<usize>,
    pressed: Rc<Cell<usize>>,
    /// The row that asks once, while it is drawn, to be scrolled into view.
    ask: Rc<Cell<Option<usize>>>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (heights, inner, pressed) = (
            self.heights.clone(),
            self.inner.clone(),
            self.pressed.clone(),
        );
        let ghosts = self.ghosts.clone();
        let ask = self.ask.clone();
        self.rows.set_a11y_ghosts(ghosts.clone());
        let rows = list(self.rows.clone(), move |ix, _, _| {
            let row = div().w_full().h(px(heights[ix]));
            if ghosts.contains(&ix) {
                return row.into_any_element();
            }
            let pressed = pressed.clone();
            let row = row
                .id(("row", ix))
                .pressable(Role::ListItem, format!("Row {ix}"), ThemeName::Dark)
                .on_click(move |_, _, _| pressed.set(ix));
            let ask = ask.clone();
            let row = row.child(
                canvas(
                    move |bounds, window, _| {
                        if ask.get() == Some(ix) {
                            ask.set(None);
                            window.request_autoscroll(bounds);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
            if ix + 1 < heights.len() {
                return row.into_any_element();
            }
            let deep = div().id("deep").h(px(20.)).flex_none().pressable(
                Role::Button,
                "Deep",
                ThemeName::Dark,
            );
            row.child(
                div()
                    .id("inner")
                    .h(px(60.))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&inner)
                    .child(div().h(px(300.)).flex_none())
                    .child(deep)
                    .scroll_focus_into_view(&inner),
            )
            .into_any_element()
        })
        .w(px(300.))
        .h(px(200.));
        div()
            .size_full()
            .child(format!("{} typed", self.typed))
            .child(
                gpui::AnyView::from(self.rail.clone())
                    .cached(StyleRefinement::default().w(px(100.)).h(px(50.))),
            )
            .child(rows)
    }
}

struct Ui {
    page: Entity<Page>,
    drawn: Rc<Cell<usize>>,
    pressed: Rc<Cell<usize>>,
    cx: VisualTestContext,
}

/// `rows` rows, the last one 100 px high, the others 50.
fn open(rows: usize) -> Ui {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (drawn, pressed) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(usize::MAX)));
    let (counter, press) = (drawn.clone(), pressed.clone());
    let (handle, page) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                let rail = cx.new(|_| Rail(counter));
                let mut heights = vec![50.; rows];
                heights[rows - 1] = 100.;
                cx.new(|_| Page {
                    rail,
                    typed: 0,
                    rows: ListState::new(rows, ListAlignment::Top, px(0.)),
                    heights,
                    inner: ScrollHandle::new(),
                    ghosts: 0..0,
                    pressed: press,
                    ask: Rc::default(),
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(800.), px(600.)));
    cx.run_until_parked();
    assert!(cx.simulate_a11y_activation());
    cx.run_until_parked();
    Ui {
        page,
        drawn,
        pressed,
        cx,
    }
}

impl Ui {
    fn change(&mut self, f: impl FnOnce(&mut Page)) {
        let page = self.page.clone();
        self.cx.update(|_, cx| {
            page.update(cx, |page, cx| {
                f(page);
                cx.notify();
            })
        });
        self.cx.run_until_parked();
    }

    fn tree(&mut self) -> Tree {
        self.cx
            .update(|window, _| Tree::of(window))
            .expect("a tree")
    }

    /// The rows in the tree, in its order.
    fn rows(&mut self) -> Vec<usize> {
        let tree = self.tree();
        tree.descendants(tree.root())
            .into_iter()
            .filter_map(|id| tree.node(id)?.label()?.strip_prefix("Row ")?.parse().ok())
            .collect()
    }

    /// Asks for `action` on the node named `name`.
    fn act(&mut self, action: Action, role: Role, name: &str) {
        let tree = self.tree();
        let id = tree.find(role, name).unwrap_or_else(|| panic!("{name}"));
        assert!(
            tree.node(id).expect("the node").supports_action(action),
            "{name} has {action:?}"
        );
        self.cx.simulate_a11y_action(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: id,
            data: None,
        });
        self.cx.run_until_parked();
    }

    /// The top and bottom of the node named `name`, from the list's top.
    fn at(&mut self, role: Role, name: &str) -> (f32, f32) {
        let tree = self.tree();
        let b = tree
            .node(tree.find(role, name).expect(name))
            .and_then(|n| n.bounds())
            .expect("bounds");
        let page = self.page.clone();
        let (scale, top) = self.cx.update(|window, cx| {
            let top = page.read(cx).rows.viewport_bounds().top();
            (window.scale_factor(), f32::from(top))
        });
        (b.y0 as f32 / scale - top, b.y1 as f32 / scale - top)
    }
}

/// GF920: typing next to the rail drew it from its kept picture, which holds
/// no nodes, so it left the tree.
#[test]
fn a_view_that_did_not_change_stays_in_the_tree() {
    let mut ui = open(10);
    assert!(ui.tree().find(Role::Button, "In the rail").is_some());
    ui.change(|page| page.typed += 1);
    assert!(ui.tree().find(Role::Button, "In the rail").is_some());
}

/// Without a screen reader the kept picture is used, as before.
#[test]
fn a_view_that_did_not_change_is_not_drawn_anew_without_a_reader() {
    let mut ui = open(10);
    ui.cx.simulate_a11y_deactivation();
    ui.cx.run_until_parked();
    ui.change(|page| page.typed += 1);
    let before = ui.drawn.get();
    ui.change(|page| page.typed += 1);
    assert_eq!(ui.drawn.get(), before);
}

/// GF934: a control that asks to be scrolled into view while the list is
/// drawn makes it lay its rows out twice in one draw.
#[test]
fn a_retried_scroll_leaves_each_row_once() {
    let mut ui = open(10);
    // The row at the bottom edge, which shows in part.
    ui.change(|page| {
        page.rows.scroll_by(px(25.));
        page.ask.set(Some(4));
    });
    assert_eq!(ui.at(Role::ListItem, "Row 4").1, 200., "it scrolled");
    let rows = ui.rows();
    let mut once = rows.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), rows.len(), "{rows:?}");
}

/// GF926: the rows next to the shown ones are in the tree, in their order
/// and place; asked for, each comes into view, and so the first is reached
/// from the last.
#[test]
fn every_row_is_reached_from_the_last_one() {
    let mut ui = open(50);
    ui.change(|page| page.rows.scroll_to_end());
    // 200 px of 50 px rows over one of 100: two rows and the last.
    assert_eq!(ui.rows(), [46, 47, 48, 49]);
    assert_eq!(ui.at(Role::ListItem, "Row 46"), (-50., 0.));
    for row in (0..=46).rev() {
        ui.act(
            Action::ScrollIntoView,
            Role::ListItem,
            &format!("Row {row}"),
        );
        assert_eq!(ui.at(Role::ListItem, &format!("Row {row}")), (0., 50.));
    }
    assert_eq!(ui.rows(), [0, 1, 2, 3, 4]);
    for row in 4..49 {
        ui.act(
            Action::ScrollIntoView,
            Role::ListItem,
            &format!("Row {row}"),
        );
        assert_eq!(ui.at(Role::ListItem, &format!("Row {row}")), (150., 200.));
    }
    // One that shows stays where it is.
    ui.act(Action::ScrollIntoView, Role::ListItem, "Row 47");
    assert_eq!(ui.at(Role::ListItem, "Row 47"), (100., 150.));
}

/// GF926: a list that follows its end keeps the row pushed off its top, and
/// goes on following until the reader asks for a row above.
#[test]
fn a_row_pushed_off_the_top_stays_while_the_last_grows() {
    let mut ui = open(10);
    ui.change(|page| page.rows.set_follow_mode(FollowMode::Tail));
    for _ in 0..10 {
        ui.change(|page| {
            page.heights[9] += 10.;
            page.rows.splice(9..10, 1);
        });
    }
    assert_eq!(ui.rows(), [8, 9]);
    ui.act(Action::ScrollIntoView, Role::ListItem, "Row 8");
    ui.change(|page| {
        page.heights[9] += 10.;
        page.rows.splice(9..10, 1);
    });
    assert_eq!(ui.at(Role::ListItem, "Row 8"), (0., 50.));
}

/// GF926: rows laid out without nodes don't end the walk: the next one above
/// them is drawn too.
#[test]
fn rows_without_nodes_are_stepped_over() {
    let mut ui = open(20);
    ui.change(|page| {
        page.ghosts = 8..10;
        page.rows.scroll_to(ListOffset {
            item_ix: 10,
            offset_in_item: px(0.),
        });
    });
    assert_eq!(ui.rows(), [7, 10, 11, 12, 13, 14]);
    assert_eq!(ui.at(Role::ListItem, "Row 7"), (-150., -100.));
}

/// GF925: a control out of sight in an area inside a row comes into view
/// through both of them, when asked for or focused.
#[test]
fn a_hidden_control_comes_into_view_through_every_area() {
    for action in [Action::ScrollIntoView, Action::Focus] {
        let mut ui = open(5);
        // The last row (from 200 px) is just below the list.
        assert_eq!(ui.rows(), [0, 1, 2, 3, 4]);
        ui.act(action, Role::Button, "Deep");
        let (top, bottom) = ui.at(Role::Button, "Deep");
        assert!(top >= 0. && bottom <= 200., "{action:?}: {top}..{bottom}");
        let page = ui.page.clone();
        let inner = ui.cx.read(|cx| page.read(cx).inner.offset().y);
        assert!(inner < px(0.), "{action:?}: the inner area scrolled");
    }
}

/// GF925: a press on a row out of sight is that row's.
#[test]
fn a_press_out_of_sight_is_the_controls_own() {
    let mut ui = open(10);
    assert_eq!(ui.rows(), [0, 1, 2, 3, 4]);
    ui.act(Action::Click, Role::ListItem, "Row 4");
    assert_eq!(ui.pressed.get(), 4);
}

/// A row whose button shows only under the pointer.
struct HoverRow;

impl Render for HoverRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("row")
            .group("row")
            .size(px(200.))
            .pressable(Role::ListItem, "The row", ThemeName::Dark)
            .child(
                div()
                    .id("delete")
                    .size(px(20.))
                    .invisible()
                    .group_hover("row", |s| s.visible())
                    .pressable(Role::Button, "Delete", ThemeName::Dark)
                    .child(div().id("inside").role(Role::Image).aria_label("An X")),
            )
    }
}

/// GF935: a control that isn't drawn isn't offered; a browser has no node
/// for it (`display: none`).
#[test]
fn a_control_that_is_not_drawn_is_hidden() {
    let app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let mut app = app;
    let (_, cx) = app.add_window_view(|_, _| HoverRow);
    cx.run_until_parked();
    assert!(cx.simulate_a11y_activation());
    cx.run_until_parked();
    let hidden = |cx: &mut VisualTestContext| {
        let tree = cx.update(|window, _| Tree::of(window)).expect("a tree");
        [
            (Role::ListItem, "The row"),
            (Role::Button, "Delete"),
            (Role::Image, "An X"),
        ]
        .map(|(role, name)| {
            let id = tree.find(role, name).expect(name);
            tree.node(id).expect("the node").is_hidden()
        })
    };
    assert_eq!(hidden(cx), [false, true, true]);
    cx.simulate_mouse_move(
        gpui::point(px(100.), px(100.)),
        None,
        gpui::Modifiers::none(),
    );
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert_eq!(hidden(cx), [false, false, false]);
}
