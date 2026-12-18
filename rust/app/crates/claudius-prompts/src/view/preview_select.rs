//! Selecting and copying the preview's native text (U08i), as a browser
//! does on the TS card: a drag selects across paragraphs and inline blocks,
//! a double-click selects a word, Cmd+C copies what `Selection.toString()`
//! would (a newline between blocks, none at a soft wrap).
//!
//! Built on gpui-kit's window-wide [`TextSelection`](gpui_kit::base::TextSelection)
//! (the transcript's text views take part in the same one): each paragraph
//! is one participant ([`TextSelectionHandle`]) whose runs are its laid-out
//! texts, one `StyledText` or one per word, and those of the paragraphs
//! inside its inline blocks; each table row is one, its cells' texts a tab
//! apart. The kit hit-tests the runs, picks words, and joins the
//! participants' copies with newlines in their document order; [`Group`]
//! adds the breaks inside a participant.
//!
//! The participants are numbered past any the kit numbers in paint order
//! (the transcript's), each preview on a range of its own, so a drag from
//! the transcript down into the preview takes in what lies between.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, Corners, Edges, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, PaintQuad, Pixels,
    Point, SharedString, Subscription, TextLayout, Window, transparent_black,
};

/// Where the previews' document orders start: past the paint-order numbers
/// the kit gives text views (1, 2, ... per frame).
const ORDER_BASE: u64 = 1 << 48;
/// Each preview's range of document orders (its participants).
const ORDER_STRIDE: u64 = 1 << 20;

static NEXT_DOC: AtomicU64 = AtomicU64::new(0);

/// The `n`th preview's first document order (the counter wraps after
/// 2^20 previews rather than overflow).
fn doc_base(n: u64) -> u64 {
    ORDER_BASE + (n % (1 << 20)) * ORDER_STRIDE
}

/// One preview's participants: a handle per paragraph (or table row), in
/// drawing order.
pub struct SelectDoc {
    handles: Vec<TextSelectionHandle>,
    copies: Vec<Rc<RefCell<String>>>,
    base: u64,
    _refresh: Vec<Subscription>,
}

impl SelectDoc {
    #[cfg(test)]
    pub(super) fn empty() -> SelectDoc {
        SelectDoc {
            handles: Vec::new(),
            copies: Vec::new(),
            base: 0,
            _refresh: Vec::new(),
        }
    }

    /// `count` participants; a selection change redraws the window (a drag
    /// moves it without a frame of its own).
    pub fn new(count: usize, window: &mut Window, cx: &mut App) -> SelectDoc {
        let base = doc_base(NEXT_DOC.fetch_add(1, Ordering::Relaxed));
        let count = count.min(ORDER_STRIDE as usize);
        let mut handles = Vec::with_capacity(count);
        let mut copies = Vec::with_capacity(count);
        let mut refresh = Vec::with_capacity(count);
        for _ in 0..count {
            let handle = TextSelectionHandle::new("", cx);
            let copy = Rc::new(RefCell::new(String::new()));
            let shown = copy.clone();
            handle.copy_with(move |_| shown.borrow().clone(), cx);
            refresh.push(handle.refresh_window_on_change(window, cx));
            handles.push(handle);
            copies.push(copy);
        }
        SelectDoc {
            handles,
            copies,
            base,
            _refresh: refresh,
        }
    }

    /// The `k`th participant's group (`None` past the ones made).
    pub(super) fn group(&self, k: usize) -> Option<Group> {
        Some(Group {
            handle: self.handles.get(k)?.clone(),
            copy: self.copies.get(k)?.clone(),
            order: self.base + k as u64,
            pieces: Rc::default(),
        })
    }

    /// How many participants there are.
    pub fn len(&self) -> usize {
        self.handles.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.handles.is_empty()
    }
}

/// One participant as it's drawn: the laid-out texts in reading order.
#[derive(Clone)]
pub(super) struct Group {
    handle: TextSelectionHandle,
    copy: Rc<RefCell<String>>,
    order: u64,
    pieces: Rc<RefCell<Vec<Piece>>>,
}

#[derive(Clone)]
struct Piece {
    text: SharedString,
    layout: TextLayout,
    /// Copied before this piece's selected text when something selected
    /// comes before it in the group: `"\n"` where a line or block ends.
    sep: &'static str,
}

impl Group {
    /// A text drawn by `layout` (a `StyledText`'s, before it lays out).
    pub(super) fn push(&self, text: SharedString, layout: &TextLayout, sep: &'static str) {
        self.pieces.borrow_mut().push(Piece {
            text,
            layout: layout.clone(),
            sep,
        });
    }

    /// `child` (the paragraph) as this participant.
    pub(super) fn wrap(self, child: AnyElement) -> SelectBlock {
        SelectBlock { group: self, child }
    }
}

/// What `pieces` copy for their `ranges`: the selected texts, with the
/// separators between them.
fn copy_text(pieces: &[(&str, &'static str)], ranges: &[Option<std::ops::Range<usize>>]) -> String {
    let mut out = String::new();
    let mut any = false;
    for ((text, sep), range) in pieces.iter().zip(ranges) {
        let Some(r) = range.clone().filter(|r| !r.is_empty()) else {
            continue;
        };
        if any {
            out.push_str(sep);
        }
        out.push_str(&text[r]);
        any = true;
    }
    out
}

/// The rectangles a selection from `start` to `end` covers in a text laid
/// out in `bounds` on lines `line_height` tall: the first line to its end,
/// the lines between whole, the last from its start.
fn quads(
    start: Point<Pixels>,
    end: Point<Pixels>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    if start.y == end.y {
        return vec![Bounds::from_corners(
            start,
            Point::new(end.x, end.y + line_height),
        )];
    }
    let mut out = vec![Bounds::from_corners(
        start,
        Point::new(bounds.right(), start.y + line_height),
    )];
    if end.y > start.y + line_height {
        out.push(Bounds::from_corners(
            Point::new(bounds.left(), start.y + line_height),
            Point::new(bounds.right(), end.y),
        ));
    }
    out.push(Bounds::from_corners(
        Point::new(bounds.left(), end.y),
        Point::new(end.x, end.y + line_height),
    ));
    out
}

/// `quads` with the ones that follow each other on a line (a row's words,
/// laid out a fraction of a pixel apart) joined, so the translucent color
/// neither gaps nor doubles between them.
fn merge(quads: Vec<Bounds<Pixels>>) -> Vec<Bounds<Pixels>> {
    let mut out: Vec<Bounds<Pixels>> = Vec::with_capacity(quads.len());
    for q in quads {
        if let Some(prev) = out.last_mut()
            && prev.top() == q.top()
            && prev.bottom() == q.bottom()
            && q.left() >= prev.left()
            && q.left() - prev.right() <= Pixels::from(2.)
        {
            *prev = Bounds::from_corners(
                prev.origin,
                Point::new(q.right().max(prev.right()), q.bottom()),
            );
            continue;
        }
        out.push(q);
    }
    out
}

/// A paragraph taking part in the window's text selection.
pub(super) struct SelectBlock {
    group: Group,
    child: AnyElement,
}

impl IntoElement for SelectBlock {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SelectBlock {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::NamedInteger(
            "ask-preview-select".into(),
            self.group.order,
        ))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
        let hitbox: Hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let text_bounds = self
            .group
            .pieces
            .borrow()
            .iter()
            .filter(|p| !p.text.is_empty())
            .map(|p| p.layout.bounds())
            .collect();
        let g = &self.group;
        let registration = TextSelectionRegistration::new(hitbox, bounds)
            .with_document_order(g.order)
            .with_text_bounds(text_bounds)
            .with_rendered_element(&g.handle, window, cx);
        g.handle.register(registration, window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        let pieces = self.group.pieces.borrow();
        let runs: Vec<TextSelectionRun> = pieces
            .iter()
            .enumerate()
            .map(|(i, p)| {
                TextSelectionRun::new(p.text.clone(), p.layout.clone(), p.layout.bounds())
                    .with_document_order(i as u64)
            })
            .collect();
        let projection = self.group.handle.update_runs(&runs, cx);
        let ranges = projection.ranges();
        let texts: Vec<(&str, &'static str)> =
            pieces.iter().map(|p| (p.text.as_ref(), p.sep)).collect();
        *self.group.copy.borrow_mut() = copy_text(&texts, ranges);
        // Over the text (inline backgrounds would hide it underneath); the
        // color is translucent, as `::selection`'s.
        let color: Hsla = gpui_kit::base::Theme::global(cx).tokens.colors.selection;
        let mut all = Vec::new();
        for (p, range) in pieces.iter().zip(ranges) {
            let Some(range) = range.clone().filter(|r| !r.is_empty()) else {
                continue;
            };
            let layout = &p.layout;
            let (Some(start), Some(end)) = (
                layout.position_for_index(range.start),
                layout.position_for_index(range.end),
            ) else {
                continue;
            };
            all.extend(quads(start, end, layout.bounds(), layout.line_height()));
        }
        for bounds in merge(all) {
            window.paint_quad(PaintQuad {
                bounds,
                background: color.into(),
                corner_radii: Corners::default(),
                border_widths: Edges::default(),
                border_color: transparent_black(),
                border_style: BorderStyle::default(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_number_past_the_kit_s_paint_orders_each_on_a_range_of_its_own() {
        // The kit numbers its text views 1, 2, ... per frame in paint
        // order: a window would need 2^32 of them to reach a preview.
        assert!(doc_base(0) >= 1 << 32, "{}", doc_base(0));
        assert_eq!(doc_base(1) - doc_base(0), ORDER_STRIDE);
        // The counter wraps; the last range ends inside u64.
        assert_eq!(doc_base(1 << 20), doc_base(0));
        assert!(doc_base(u64::MAX).checked_add(ORDER_STRIDE).is_some());
    }
    use gpui_kit::{point, px, size};

    #[test]
    fn a_copy_joins_the_selected_pieces_with_their_breaks() {
        let pieces = [("ab ", ""), ("cd", ""), ("ef ", "\n"), ("gh", "")];
        // From inside the first word to inside the third: the row break
        // between "cd" and "ef" is copied, as `Selection.toString()`.
        let ranges = [Some(1..3), Some(0..2), Some(0..2), None];
        assert_eq!(copy_text(&pieces, &ranges), "b cd\nef");
        // A selection starting at a break doesn't copy it.
        let ranges = [None, None, Some(0..3), Some(0..1)];
        assert_eq!(copy_text(&pieces, &ranges), "ef g");
        // Empty ranges are nothing.
        assert_eq!(copy_text(&pieces, &[Some(0..0), None, None, None]), "");
    }

    #[test]
    fn quads_a_line_apart_join_and_others_stay() {
        let q = |x0: f32, x1: f32, y: f32| {
            Bounds::from_corners(point(px(x0), px(y)), point(px(x1), px(y + 20.)))
        };
        // A row's words, a fraction apart (or touching, or overlapping by
        // the rounding): one quad.
        assert_eq!(
            merge(vec![q(0., 30.5, 0.), q(31., 50., 0.), q(50., 70., 0.)]),
            [q(0., 70., 0.)]
        );
        // On another line, or farther than 2 px: kept.
        assert_eq!(
            merge(vec![q(0., 30., 0.), q(0., 30., 20.), q(40., 50., 20.)]),
            [q(0., 30., 0.), q(0., 30., 20.), q(40., 50., 20.)]
        );
        // A line's quad after the next line's start (a wrapped run) isn't
        // joined backwards.
        assert_eq!(
            merge(vec![q(50., 90., 0.), q(10., 30., 0.)]),
            [q(50., 90., 0.), q(10., 30., 0.)]
        );
    }

    #[test]
    fn a_selection_covers_its_lines_between_its_ends() {
        let b = Bounds::new(point(px(10.), px(0.)), size(px(100.), px(60.)));
        let one = quads(point(px(20.), px(0.)), point(px(50.), px(0.)), b, px(20.));
        assert_eq!(
            one,
            [Bounds::from_corners(
                point(px(20.), px(0.)),
                point(px(50.), px(20.))
            )]
        );
        let three = quads(point(px(40.), px(0.)), point(px(30.), px(40.)), b, px(20.));
        assert_eq!(
            three,
            [
                Bounds::from_corners(point(px(40.), px(0.)), point(px(110.), px(20.))),
                Bounds::from_corners(point(px(10.), px(20.)), point(px(110.), px(40.))),
                Bounds::from_corners(point(px(10.), px(40.)), point(px(30.), px(60.))),
            ]
        );
        // Two adjacent lines: no middle.
        assert_eq!(
            quads(point(px(40.), px(0.)), point(px(30.), px(20.)), b, px(20.)).len(),
            2
        );
    }
}
