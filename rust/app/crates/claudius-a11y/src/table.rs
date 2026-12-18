//! Table semantics (U22i4): what a `<table>`'s parts tell assistive
//! technology beyond their roles.
//!
//! A browser works a table's row and column indices, its counts and a
//! cell's `colspan` out of the DOM, and reads `aria-sort` off a `<th>`.
//! GPUI draws `div`s, so a page states them on the Table, Row, ColumnHeader
//! and Cell nodes it draws:
//!
//! - **Indices and counts**: GPUI's own builder (gpui-pre 0.3.12
//!   `elements/div.rs` ~1521-1544: `aria_row_index`, `aria_column_index`,
//!   `aria_row_count`, `aria_column_count` on `StatefulInteractiveElement`,
//!   written onto the node at ~3643-3654). Zero-based, with the header row
//!   as row 0, and the counts include it. AccessKit 0.24.1 doesn't say
//!   (`lib.rs` ~1993-1996 has no docs); this is how gpui-component's
//!   DataTable writes them (`table/state.rs` ~2130 and ~2365,
//!   `table/data_table.rs` ~247), the one writer in the pinned crates that
//!   numbers a header row. gpui-base's unstyled `TableRow` / `TableCell`
//!   docs say one-based instead (`table.rs` ~170 / ~228). A paged table
//!   counts the rows of its page, as the DOM holds only those.
//! - **The sort direction and a cell's column span**: GPUI's builder has
//!   neither (its `AriaProperties`, `div.rs` ~2153-2178, has no sort and no
//!   span), so [`TablePart`] writes them, as [`crate::A11yExtra`] writes the
//!   other properties the builder lacks. [`TableExt::a11y_sort`] takes
//!   AccessKit's [`SortDirection`] (accesskit 0.24.1 `lib.rs` ~517, set at
//!   ~2142): `Ascending` / `Descending` are `aria-sort`'s, and `None`
//!   writes nothing, which is `aria-sort="none"` (AccessKit has no `None`
//!   variant).
//!
//! End the chain with it, after `.a11y()`, so the element inside stays an
//! [`crate::A11yExtra`] around a `Stateful<Div>` (Tab's scroll into view and
//! gpui-kit's test observation work on that shape):
//!
//! ```ignore
//! div()
//!     .id("cost-sort-totalUsd")
//!     .pressable(Role::ColumnHeader, "Cost", theme)
//!     .aria_column_index(5)
//!     .on_click(cx.listener(Self::sort_by_cost))
//!     .a11y()
//!     .a11y_sort(SortDirection::Descending)
//! ```
//!
//! While [`crate::probe::enable`] is on, each one drawn records its whole
//! node for [`crate::probe::find`] (over the one the [`crate::A11yExtra`]
//! inside it recorded).
//!
//! # In tests
//!
//! [`drawn`] reads a table back from the probe as rows of cells, top to
//! bottom and left to right, and [`TableNode`] reads a probed node's
//! indices, counts, span and sort direction. The probe can't see the tree
//! (see [`crate::probe`]), so a table's parts are found by their element-id
//! paths: each Row and cell needs an id, and is drawn under the Table's.
//!
//! **What reaches a screen reader today: none of it on macOS.** The pinned
//! adapters read none of the indices, counts or spans (`accesskit_macos`
//! 0.26.3 `node.rs` maps the roles only, ~43-122, and gives
//! `accessibilityRows` to selectable containers only, ~1079-1092 / ~1245;
//! `accesskit_windows` 0.34.0 and `accesskit_atspi_common` 0.19.1 neither),
//! and only the Windows adapter reads the sort direction (`node.rs`
//! ~514-524, UIA's `AriaProperties` `sort=`). They are in the AccessKit
//! tree for the adapters that will (TODO U22i4a).

use std::cmp::Ordering;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement, Interactivity, IntoElement, LayoutId, ParentElement, Pixels, Role,
    StatefulInteractiveElement, StyleRefinement, Styled, Window, accesskit,
};

pub use gpui_kit::accesskit::SortDirection;

use crate::probe::{self, Snapshot};

/// What a table part writes beyond GPUI's builder, each only when set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cells {
    /// `aria-sort` on a column header: `None` is `"none"`.
    pub sort: Option<SortDirection>,
    /// A cell's `colspan` (`None`: one column).
    pub column_span: Option<usize>,
}

impl Cells {
    /// Writes the set properties onto `node`.
    pub fn write(&self, node: &mut accesskit::Node) {
        if let Some(sort) = self.sort {
            node.set_sort_direction(sort);
        }
        if let Some(span) = self.column_span {
            node.set_column_span(span);
        }
    }
}

/// An element whose AccessKit node also carries [`Cells`]: see the
/// [module docs](self). It adds no layout node, focus stop or
/// accessibility node of its own.
pub struct TablePart<E> {
    inner: E,
    cells: Cells,
}

impl<E> TablePart<E> {
    /// `inner` with nothing set yet.
    pub fn new(inner: E) -> Self {
        Self {
            inner,
            cells: Cells::default(),
        }
    }

    /// The properties it writes.
    pub fn cells(&self) -> Cells {
        self.cells
    }

    /// See [`TableExt::a11y_sort`].
    pub fn a11y_sort(mut self, sort: impl Into<Option<SortDirection>>) -> Self {
        self.cells.sort = sort.into();
        self
    }

    /// See [`TableExt::a11y_column_span`].
    pub fn a11y_column_span(mut self, span: usize) -> Self {
        self.cells.column_span = Some(span);
        self
    }
}

/// Starts a [`TablePart`] on any element.
pub trait TableExt: Element + Sized {
    /// A column header's sort direction (`aria-sort`): `None` for a column
    /// the table is not sorted by.
    fn a11y_sort(self, sort: impl Into<Option<SortDirection>>) -> TablePart<Self> {
        TablePart::new(self).a11y_sort(sort)
    }

    /// The number of columns a cell spans (`colspan`).
    fn a11y_column_span(self, span: usize) -> TablePart<Self> {
        TablePart::new(self).a11y_column_span(span)
    }
}

impl<E: Element> TableExt for E {}

impl<E: Element> IntoElement for TablePart<E> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl<E: Styled> Styled for TablePart<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl<E: InteractiveElement> InteractiveElement for TablePart<E> {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}

impl<E: StatefulInteractiveElement> StatefulInteractiveElement for TablePart<E> {}

impl<E: ParentElement> ParentElement for TablePart<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements)
    }
}

impl<E: Element> Element for TablePart<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let state = self
            .inner
            .prepaint(id, inspector, bounds, layout, window, cx);
        // After the inner element's own record (an `A11yExtra` inside writes
        // one at the same id): this one has the whole node.
        if let Some(id) = id
            && probe::enabled()
        {
            probe::record(id, self, bounds, window);
        }
        state
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner
            .paint(id, inspector, bounds, layout, prepaint, window, cx)
    }

    fn a11y_role(&self) -> Option<gpui_kit::Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
        self.cells.write(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui_kit::A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder)
    }
}

/// A probed node's table properties (on [`crate::probe::Snapshot`]).
pub trait TableNode {
    /// A Row's or a cell's row (0 the header row).
    fn row_index(&self) -> Option<usize>;
    /// A cell's or a column header's column (0 the first).
    fn column_index(&self) -> Option<usize>;
    /// A Table's rows, its header row included.
    fn row_count(&self) -> Option<usize>;
    /// A Table's columns.
    fn column_count(&self) -> Option<usize>;
    /// A cell's `colspan`, `None` when unset (one column).
    fn column_span(&self) -> Option<usize>;
    /// A column header's `aria-sort`, `None` for `"none"`.
    fn sort(&self) -> Option<SortDirection>;
}

impl TableNode for Snapshot {
    fn row_index(&self) -> Option<usize> {
        self.node().row_index()
    }

    fn column_index(&self) -> Option<usize> {
        self.node().column_index()
    }

    fn row_count(&self) -> Option<usize> {
        self.node().row_count()
    }

    fn column_count(&self) -> Option<usize> {
        self.node().column_count()
    }

    fn column_span(&self) -> Option<usize> {
        self.node().column_span()
    }

    fn sort(&self) -> Option<SortDirection> {
        self.node().sort_direction()
    }
}

/// The roles that hold rows.
const TABLES: [Role; 4] = [Role::Table, Role::Grid, Role::TreeGrid, Role::ListGrid];

/// The roles of a row's cells.
const CELLS: [Role; 4] = [
    Role::Cell,
    Role::GridCell,
    Role::ColumnHeader,
    Role::RowHeader,
];

/// A table as the probe saw it drawn: see [`drawn`].
#[derive(Clone, Debug)]
pub struct Drawn {
    /// The Table node.
    pub table: Snapshot,
    /// Its Rows, top to bottom.
    pub rows: Vec<DrawnRow>,
}

/// One drawn Row of a [`Drawn`] table.
#[derive(Clone, Debug)]
pub struct DrawnRow {
    /// The Row node.
    pub row: Snapshot,
    /// Its cells (Cells, ColumnHeaders, RowHeaders), left to right.
    pub cells: Vec<Snapshot>,
}

impl Drawn {
    /// Each row's cells' names, top to bottom and left to right.
    pub fn names(&self) -> Vec<Vec<Option<String>>> {
        self.rows
            .iter()
            .map(|r| {
                r.cells
                    .iter()
                    .map(|c| c.name().map(str::to_owned))
                    .collect()
            })
            .collect()
    }
}

/// Whether `node` is drawn inside `outer` (its id path goes on from
/// `outer`'s).
fn inside(outer: &Snapshot, node: &Snapshot) -> bool {
    node.path.len() > outer.path.len() && node.path.starts_with(&outer.path)
}

/// The innermost probed node around `node` whose role is one of `roles`.
fn nearest<'a>(nodes: &'a [Snapshot], node: &Snapshot, roles: &[Role]) -> Option<&'a Snapshot> {
    nodes
        .iter()
        .filter(|n| n.role().is_some_and(|r| roles.contains(&r)) && inside(n, node))
        .max_by_key(|n| n.path.len())
}

/// Top to bottom (`y`) or left to right (`x`), by the laid-out origin.
fn by(axis: fn(&Bounds<Pixels>) -> Pixels) -> impl Fn(&Snapshot, &Snapshot) -> Ordering {
    move |a, b| {
        let at = |s: &Snapshot| s.bounds.as_ref().map(axis);
        at(a).partial_cmp(&at(b)).unwrap_or(Ordering::Equal)
    }
}

/// The table whose own id is `id` in `window`'s last frame (as
/// [`crate::probe::find`]), with the Rows drawn inside it (not inside a
/// table nested in it) top to bottom, each with the cells drawn inside it
/// left to right. Only probed nodes count: end each part's chain in
/// `.a11y()` (or a [`TablePart`]).
///
/// # Panics
///
/// As [`crate::probe::find`], if more than one drawn element has the id.
pub fn drawn(window: &Window, id: &str) -> Option<Drawn> {
    let table = probe::find(window, id)?;
    let nodes = probe::all(window);
    let mut rows: Vec<DrawnRow> = nodes
        .iter()
        .filter(|n| {
            n.role() == Some(Role::Row)
                && nearest(&nodes, n, &TABLES).is_some_and(|t| t.path == table.path)
        })
        .map(|row| {
            let mut cells: Vec<Snapshot> = nodes
                .iter()
                .filter(|n| {
                    n.role().is_some_and(|r| CELLS.contains(&r))
                        && nearest(&nodes, n, &[Role::Row]).is_some_and(|r| r.path == row.path)
                })
                .cloned()
                .collect();
            cells.sort_by(by(|r| r.origin.x));
            DrawnRow {
                row: row.clone(),
                cells,
            }
        })
        .collect();
    rows.sort_by(|a, b| by(|r| r.origin.y)(&a.row, &b.row));
    Some(Drawn { table, rows })
}
