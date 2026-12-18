//! Table semantics (U22i4): `TablePart` writes the sort direction and a
//! cell's column span onto the node of the element it wraps, keeps what the
//! element and an `A11yExtra` inside it write, and records the whole node
//! for the probe; `table::drawn` reads a drawn table back as rows of cells
//! (top to bottom, left to right), leaving out what a nested table or
//! another table holds. macOS (the CoreText text system, as the pages'
//! view tests).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_a11y::probe::{self, node_of};
use claudius_a11y::table::{self, SortDirection, TableExt as _, TableNode as _};
use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement, Modifiers,
    ParentElement as _, Render, Stateful, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, TestDispatcher, VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

fn header(id: &'static str, name: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .pressable(Role::ColumnHeader, name, ThemeName::Dark)
        .on_click(|_, _, _| {})
}

#[test]
fn a_sort_direction_is_written_onto_the_wrapped_node() {
    for sort in [SortDirection::Ascending, SortDirection::Descending] {
        let n = node_of(
            header("cost", "Cost")
                .aria_column_index(5)
                .a11y()
                .a11y_sort(sort),
        );
        assert_eq!(n.sort(), Some(sort));
        // What the element writes stays.
        assert_eq!(
            (n.role(), n.name()),
            (Some(Role::ColumnHeader), Some("Cost"))
        );
        assert_eq!(n.column_index(), Some(5));
        assert!(n.focusable() && n.clickable());
        // Nothing it wasn't given.
        assert_eq!(n.column_span(), None);
    }
}

#[test]
fn no_sort_direction_writes_nothing() {
    // `aria-sort="none"`: AccessKit has no `None` direction.
    let n = node_of(header("turns", "Turns").a11y().a11y_sort(None));
    assert_eq!(n.sort(), None);
    assert_eq!(n.name(), Some("Turns"));
    // As the bare element.
    let bare = node_of(header("turns", "Turns"));
    assert_eq!(n.node(), bare.node());
}

#[test]
fn a_column_span_and_a_sort_chain_and_keep_a11y_extra_s_properties() {
    let cell = node_of(
        div()
            .id("empty")
            .role(Role::Cell)
            .aria_label("No sessions.")
            .aria_column_index(0)
            .a11y()
            .a11y_column_span(7),
    );
    assert_eq!(cell.column_span(), Some(7));
    assert_eq!(cell.column_index(), Some(0));
    assert_eq!(cell.sort(), None);
    // Both, on one wrapper; the A11yExtra inside still writes its own.
    let both = node_of(
        header("both", "Both")
            .a11y_disabled(true)
            .a11y_sort(SortDirection::Ascending)
            .a11y_column_span(2),
    );
    assert_eq!(both.sort(), Some(SortDirection::Ascending));
    assert_eq!(both.column_span(), Some(2));
    assert!(both.disabled());
    // The last call wins.
    let again = node_of(
        header("again", "Again")
            .a11y_sort(SortDirection::Ascending)
            .a11y_sort(SortDirection::Descending),
    );
    assert_eq!(again.sort(), Some(SortDirection::Descending));
}

/// A table of two columns: a plain header and a sortable one, two body
/// rows (the first holding a link and a nested table), and a second table
/// beside it.
struct Grid {
    /// The second column's direction, `None` until its header is clicked.
    sort: Option<SortDirection>,
    /// Draw the body rows bottom first.
    flipped: bool,
}

impl Grid {
    fn row(
        id: &'static str,
        index: usize,
        a: &'static str,
        inner: Option<Div>,
    ) -> impl IntoElement {
        let cell = |id: String, col: usize| {
            div()
                .id(gpui::ElementId::Name(id.into()))
                .w(px(120.))
                .h(px(24.))
                .role(Role::Cell)
                .aria_column_index(col)
        };
        div()
            .id(id)
            .flex()
            .role(Role::Row)
            .aria_row_index(index)
            .child(cell(format!("{id}-a"), 0).aria_label(a).a11y())
            .child(
                cell(format!("{id}-b"), 1)
                    .child(
                        div()
                            .id(gpui::ElementId::Name(format!("{id}-link").into()))
                            .size(px(10.))
                            .pressable(Role::Link, "open", ThemeName::Dark)
                            .on_click(|_, _, _| {})
                            .a11y(),
                    )
                    .children(inner)
                    .a11y(),
            )
            .a11y()
    }
}

impl Render for Grid {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let nested = div().child(
            div()
                .id("inner")
                .role(Role::Table)
                .child(
                    div()
                        .id("inner-row")
                        .role(Role::Row)
                        .aria_row_index(0)
                        .child(div().id("inner-cell").size(px(4.)).role(Role::Cell).a11y())
                        .a11y(),
                )
                .a11y(),
        );
        let first = Self::row("r1", 1, "first", Some(nested));
        let second = Self::row("r2", 2, "second", None);
        let body = if self.flipped {
            div().child(second).child(first)
        } else {
            div().child(first).child(second)
        };
        div()
            .size_full()
            .flex()
            .gap(px(20.))
            .child(
                div()
                    .id("t")
                    .role(Role::Table)
                    .aria_row_count(3)
                    .aria_column_count(2)
                    .child(
                        div()
                            .id("head")
                            .flex()
                            .role(Role::Row)
                            .aria_row_index(0)
                            // Drawn right to left: the cells come back by
                            // their place, not their order.
                            .flex_row_reverse()
                            .justify_end()
                            .child(
                                div()
                                    .id("h-b")
                                    .w(px(120.))
                                    .h(px(24.))
                                    .pressable(Role::ColumnHeader, "B", ThemeName::Dark)
                                    .aria_column_index(1)
                                    .on_click(cx.listener(|g, _, _, cx| {
                                        g.sort = Some(match g.sort {
                                            Some(SortDirection::Descending) => {
                                                SortDirection::Ascending
                                            }
                                            _ => SortDirection::Descending,
                                        });
                                        cx.notify();
                                    }))
                                    .a11y()
                                    .a11y_sort(self.sort),
                            )
                            .child(
                                div()
                                    .id("h-a")
                                    .w(px(120.))
                                    .h(px(24.))
                                    .role(Role::ColumnHeader)
                                    .aria_label("A")
                                    .aria_column_index(0)
                                    .a11y(),
                            )
                            .a11y(),
                    )
                    .child(body)
                    .a11y(),
            )
            .child(
                div()
                    .id("other")
                    .role(Role::Table)
                    .child(
                        div()
                            .id("other-row")
                            .role(Role::Row)
                            .child(div().id("other-cell").size(px(4.)).role(Role::Cell).a11y())
                            .a11y(),
                    )
                    .a11y(),
            )
            // No A11yExtra inside: the table part alone records it.
            .child(
                div()
                    .id("bare")
                    .size(px(4.))
                    .role(Role::ColumnHeader)
                    .aria_label("Bare")
                    .a11y_sort(SortDirection::Ascending),
            )
    }
}

fn open(app: &mut TestAppContext) -> (Entity<Grid>, VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (handle, grid) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Grid {
                    sort: None,
                    flipped: false,
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(800.), px(300.)));
    draw(&mut cx);
    (grid, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.render_frame(cx));
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn ids(t: &table::Drawn) -> Vec<Vec<String>> {
    t.rows
        .iter()
        .map(|r| {
            std::iter::once(&r.row)
                .chain(&r.cells)
                .map(|n| n.path.last().cloned().unwrap_or_default())
                .collect()
        })
        .collect()
}

#[test]
fn drawn_reads_the_rows_top_to_bottom_and_their_cells_left_to_right() {
    let mut app = app();
    let (_, mut cx) = open(&mut app);
    let t = cx
        .update(|window, _| table::drawn(window, "t"))
        .expect("drawn");
    assert_eq!(t.table.role(), Some(Role::Table));
    assert_eq!(
        (t.table.row_count(), t.table.column_count()),
        (Some(3), Some(2))
    );
    // The nested table's row and cell, the other table's, and the link
    // inside a cell are none of its rows or cells.
    assert_eq!(
        ids(&t),
        [
            ["head", "h-a", "h-b"],
            ["r1", "r1-a", "r1-b"],
            ["r2", "r2-a", "r2-b"]
        ]
    );
    let indices: Vec<Vec<Option<usize>>> = t
        .rows
        .iter()
        .map(|r| {
            std::iter::once(r.row.row_index())
                .chain(r.cells.iter().map(|c| c.column_index()))
                .collect()
        })
        .collect();
    assert_eq!(
        indices,
        [
            [Some(0), Some(0), Some(1)],
            [Some(1), Some(0), Some(1)],
            [Some(2), Some(0), Some(1)]
        ]
    );
    assert_eq!(
        t.names(),
        [
            [Some("A".to_owned()), Some("B".to_owned())],
            [Some("first".to_owned()), None],
            [Some("second".to_owned()), None]
        ]
    );
    let inner = cx
        .update(|window, _| table::drawn(window, "inner"))
        .expect("the nested table");
    assert_eq!(ids(&inner), [["inner-row", "inner-cell"]]);
    assert!(
        cx.update(|window, _| table::drawn(window, "nowhere"))
            .is_none()
    );
}

#[test]
fn rows_drawn_in_another_order_come_back_by_their_place() {
    let mut app = app();
    let (grid, mut cx) = open(&mut app);
    cx.update(|_, cx| {
        grid.update(cx, |g, cx| {
            g.flipped = true;
            cx.notify();
        })
    });
    draw(&mut cx);
    let t = cx
        .update(|window, _| table::drawn(window, "t"))
        .expect("drawn");
    let rows: Vec<String> = t
        .rows
        .iter()
        .map(|r| r.row.path.last().cloned().unwrap_or_default())
        .collect();
    assert_eq!(rows, ["head", "r2", "r1"]);
}

#[test]
fn the_probe_sees_the_sort_direction_follow_a_click() {
    let mut app = app();
    let (_, mut cx) = open(&mut app);
    let find = |cx: &mut VisualTestContext, id: &str| {
        cx.update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    };
    let b = find(&mut cx, "h-b");
    assert_eq!(b.sort(), None);
    assert_eq!(b.column_index(), Some(1));
    assert_eq!(find(&mut cx, "h-a").sort(), None);
    let at = b.bounds.expect("drawn").center();
    for want in [
        SortDirection::Descending,
        SortDirection::Ascending,
        SortDirection::Descending,
    ] {
        cx.simulate_click(at, Modifiers::none());
        draw(&mut cx);
        let b = find(&mut cx, "h-b");
        assert_eq!(b.sort(), Some(want));
        // One node at the id, with the rest of what it writes.
        assert_eq!((b.role(), b.name()), (Some(Role::ColumnHeader), Some("B")));
        assert!(b.focusable() && b.clickable());
    }
    // A table part with no A11yExtra inside is recorded too.
    let bare = find(&mut cx, "bare");
    assert_eq!(bare.sort(), Some(SortDirection::Ascending));
    assert_eq!(bare.name(), Some("Bare"));
}

#[test]
fn kits_queries_still_see_a_sortable_header_wrapped_after_a11y() {
    // The order the module docs ask for keeps the A11yExtra around the
    // `Stateful<Div>`, which gpui-kit's test observation registers.
    let mut app = app();
    let (_, mut cx) = open(&mut app);
    cx.update(|window, _| {
        let b = window.find_by_label("B");
        assert_eq!(b.role(), Some(Role::ColumnHeader));
    });
}
