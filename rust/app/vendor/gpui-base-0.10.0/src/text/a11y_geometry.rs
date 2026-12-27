//! Claudius U22a / U22f3: where a [`TextView`](super::TextView) laid out its
//! blocks and its text, for an accessibility tree built over it.
//!
//! gpui-kit's `TextView` writes no accessibility nodes, and keeps its layout
//! to itself: a caller that describes the text to a screen reader (the
//! transcript's markdown nodes) could only give every node the whole view's
//! bounds, and had no text runs for word and character navigation.
//!
//! [`collect_text_geometry`] runs a closure (an element's prepaint) and
//! returns, for each `TextView` prepainted inside it, one [`TextGeometry`]:
//! each top-level block's bounds ([`BlockGeometry::bounds`]) and the text
//! its `Inline` elements laid out, row by row, with each glyph's extent.
//! [`BlockGeometry::text_runs`] turns a range of a block's text into
//! AccessKit `TextRun` nodes, one per laid-out row, as gpui-base's own input
//! does for its text (`input/base/a11y_text.rs`): characters are grapheme
//! clusters, word starts follow AccessKit's convention (a word starts at the
//! first character after whitespace, which stays with the word before it),
//! and each character has its position and advance in the run.
//!
//! Nothing here runs unless an accessibility client is active: the blocks are
//! wrapped in a layout-transparent [`A11yBlock`] only then, and a laid-out
//! text reports itself only inside a collection. Outside one the cost is a
//! thread-local read per text element.

use std::{cell::RefCell, ops::Range};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, SharedString, TextLayout, Window, accesskit,
};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{inline::glyph_boxes, node::BlockNode};

/// AccessKit's per-run lists hold `u8`s, so a run holds at most this many
/// characters (as `input/base/a11y_text.rs`).
const RUN_CHARACTERS: usize = u8::MAX as usize;

/// One `TextView`'s layout in a frame, as [`collect_text_geometry`] saw it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextGeometry {
    scale_factor: f32,
    blocks: Vec<BlockGeometry>,
}

impl TextGeometry {
    /// Every top-level block of the document, in document order, those that
    /// draw nothing (a link definition) included.
    pub fn blocks(&self) -> &[BlockGeometry] {
        &self.blocks
    }

    /// The window's scale factor when it was laid out: AccessKit's bounds and
    /// character positions are in physical pixels.
    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }
}

/// One top-level block of a [`TextGeometry`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockGeometry {
    renders: bool,
    bounds: Option<Bounds<Pixels>>,
    pieces: Vec<TextPiece>,
}

/// One laid-out text element of a block (a paragraph's, a heading's, a code
/// block's text, or a piece of a paragraph broken by an image).
#[derive(Clone, Debug, PartialEq)]
struct TextPiece {
    text: SharedString,
    origin: gpui::Point<Pixels>,
    line_height: Pixels,
    /// Each row's bytes of `text` and its row number. The rows cover the text
    /// end to end: a hard line break ends the row before it.
    rows: Vec<(Range<usize>, usize)>,
    /// Each glyph's bytes of `text`, row and horizontal extent past `origin`.
    glyphs: Vec<(Range<usize>, usize, Pixels, Pixels)>,
}

impl BlockGeometry {
    /// Whether the block draws anything: a link definition, a break or an
    /// unknown node doesn't, as `TextView` skips them in its flow.
    pub fn renders(&self) -> bool {
        self.renders
    }

    /// Where the block was laid out this frame, in window coordinates;
    /// `None` for a block that wasn't (scrolled out of a virtualized view).
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.bounds
    }

    /// The text the block's text elements laid out, in layout order, joined:
    /// the byte space of [`Self::text_runs`]. List markers and other text
    /// drawn as plain labels are not part of it.
    pub fn text(&self) -> String {
        self.pieces
            .iter()
            .map(|piece| piece.text.as_ref())
            .collect()
    }

    /// AccessKit `TextRun` nodes for the bytes `range` of [`Self::text`]: one
    /// for each row of text the range reaches (a row longer than a run's 255
    /// characters continues over runs linked as next and previous on the
    /// line), each with its text as the value, its characters' lengths, the
    /// word starts, each character's position and advance in the run and the
    /// run's bounds, in physical pixels at `scale_factor`. `id` names run
    /// `i`. `None` when the range doesn't fall on character boundaries or a
    /// character is longer than 255 bytes.
    pub fn text_runs(
        &self,
        range: Range<usize>,
        scale_factor: f32,
        mut id: impl FnMut(usize) -> accesskit::NodeId,
    ) -> Option<Vec<(accesskit::NodeId, accesskit::Node)>> {
        let text = self.text();
        if range.start > range.end
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            return None;
        }
        let word_starts = word_starts(&text, range.clone());
        let mut runs: Vec<(accesskit::NodeId, accesskit::Node)> = Vec::new();
        let mut base = 0;
        for piece in &self.pieces {
            let piece_range = base..base + piece.text.len();
            for (row_bytes, row) in &piece.rows {
                let start = (base + row_bytes.start).max(range.start);
                let end = (base + row_bytes.end).min(range.end);
                if start >= end {
                    continue;
                }
                let graphemes: Vec<(usize, &str)> = text[start..end]
                    .grapheme_indices(true)
                    .map(|(at, g)| (start + at, g))
                    .collect();
                if graphemes
                    .iter()
                    .any(|(_, g)| g.len() > usize::from(u8::MAX))
                {
                    return None;
                }
                for (index, chunk) in graphemes.chunks(RUN_CHARACTERS).enumerate() {
                    let node =
                        piece.run_node(chunk, *row, piece_range.start, &word_starts, scale_factor);
                    let run_id = id(runs.len());
                    runs.push((run_id, node));
                    if index > 0 {
                        let count = runs.len();
                        let previous = runs[count - 2].0;
                        runs[count - 1].1.set_previous_on_line(previous);
                        runs[count - 2].1.set_next_on_line(run_id);
                    }
                }
            }
            base = piece_range.end;
        }
        Some(runs)
    }
}

impl TextPiece {
    /// One run: `graphemes` (byte offsets into the block's text, which this
    /// piece starts at `base` of) on row `row`.
    fn run_node(
        &self,
        graphemes: &[(usize, &str)],
        row: usize,
        base: usize,
        word_starts: &[usize],
        scale: f32,
    ) -> accesskit::Node {
        let mut node = accesskit::Node::new(accesskit::Role::TextRun);
        node.set_value(graphemes.iter().map(|(_, g)| *g).collect::<String>());
        node.set_character_lengths(
            graphemes
                .iter()
                .map(|(_, g)| g.len() as u8)
                .collect::<Vec<_>>(),
        );
        node.set_word_starts(
            graphemes
                .iter()
                .enumerate()
                .filter(|(_, (at, _))| word_starts.binary_search(at).is_ok())
                .map(|(index, _)| index as u8)
                .collect::<Vec<_>>(),
        );
        // Each character's extent on the row: the glyphs drawing its bytes,
        // or, for one with no glyph (a line break), none wide where the
        // previous one ended.
        let row_left = self
            .glyphs
            .iter()
            .filter(|glyph| glyph.1 == row)
            .map(|glyph| glyph.2)
            .fold(None, |min: Option<Pixels>, left| {
                Some(min.map_or(left, |m| m.min(left)))
            })
            .unwrap_or(Pixels::ZERO);
        let mut previous_right = row_left;
        let extents: Vec<(Pixels, Pixels)> = graphemes
            .iter()
            .map(|(at, g)| {
                let bytes = at - base..at - base + g.len();
                let extent = self
                    .glyphs
                    .iter()
                    .filter(|glyph| {
                        glyph.1 == row && glyph.0.start < bytes.end && bytes.start < glyph.0.end
                    })
                    .fold(None, |acc: Option<(Pixels, Pixels)>, glyph| {
                        Some(acc.map_or((glyph.2, glyph.3), |(l, r)| {
                            (l.min(glyph.2), r.max(glyph.3))
                        }))
                    })
                    .unwrap_or((previous_right, previous_right));
                previous_right = extent.1;
                extent
            })
            .collect();
        let left = extents
            .iter()
            .map(|e| e.0)
            .reduce(Pixels::min)
            .unwrap_or(row_left);
        let right = extents.iter().map(|e| e.1).fold(left, Pixels::max);
        let top = self.origin.y + self.line_height * row as f32;
        node.set_character_positions(
            extents
                .iter()
                .map(|(l, _)| f32::from(*l - left) * scale)
                .collect::<Vec<_>>(),
        );
        node.set_character_widths(
            extents
                .iter()
                .map(|(l, r)| f32::from(*r - *l) * scale)
                .collect::<Vec<_>>(),
        );
        node.set_bounds(accesskit::Rect {
            x0: f64::from(f32::from(self.origin.x + left) * scale),
            y0: f64::from(f32::from(top) * scale),
            x1: f64::from(f32::from(self.origin.x + right) * scale),
            y1: f64::from(f32::from(top + self.line_height) * scale),
        });
        node
    }
}

/// The byte offsets in `range` of `text` where a word starts: the first
/// character after whitespace, never the text's first.
fn word_starts(text: &str, range: Range<usize>) -> Vec<usize> {
    let mut was_space = true;
    let mut starts = Vec::new();
    for (at, grapheme) in text.grapheme_indices(true) {
        if at >= range.end {
            break;
        }
        let is_space = grapheme.chars().all(char::is_whitespace);
        if was_space && !is_space && at != 0 && at >= range.start {
            starts.push(at);
        }
        was_space = is_space;
    }
    starts
}

/// What a collection holds while it runs.
#[derive(Default)]
struct Collector {
    done: Vec<TextGeometry>,
    /// The views being prepainted (a `TextView` inside another's block nests),
    /// each with the block being prepainted in it.
    open: Vec<(TextGeometry, Option<usize>)>,
}

thread_local! {
    static COLLECTOR: RefCell<Option<Collector>> = const { RefCell::new(None) };
}

/// Runs `f` (a prepaint) and returns the layout of every `TextView`
/// prepainted inside it, in the order they were. Only a frame drawn with an
/// accessibility client active wraps a view's blocks to report their bounds;
/// in any other the blocks have no bounds (their text is still reported).
pub fn collect_text_geometry<R>(f: impl FnOnce() -> R) -> (R, Vec<TextGeometry>) {
    /// Puts the collection that was running back on drop, so a panic inside
    /// `f` cannot leave this one installed.
    struct Restore(Option<Option<Collector>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                COLLECTOR.with(|c| *c.borrow_mut() = previous);
            }
        }
    }
    let mut restore = Restore(Some(
        COLLECTOR.with(|c| c.replace(Some(Collector::default()))),
    ));
    let result = f();
    let mine = COLLECTOR.with(|c| c.replace(restore.0.take().flatten()));
    (result, mine.map(|c| c.done).unwrap_or_default())
}

fn collecting() -> bool {
    COLLECTOR.with(|c| c.borrow().is_some())
}

/// A `TextView` being prepainted inside a collection: [`ViewScope::begin`]
/// before its content's prepaint, dropped after it.
pub(super) struct ViewScope(bool);

impl ViewScope {
    /// Opens a view with `blocks`' top-level blocks, when a collection runs.
    pub(super) fn begin(blocks: &[BlockNode], window: &Window) -> Self {
        if !collecting() {
            return Self(false);
        }
        let geometry = TextGeometry {
            scale_factor: window.scale_factor(),
            blocks: blocks
                .iter()
                .map(|block| BlockGeometry {
                    renders: !matches!(
                        block,
                        BlockNode::Definition { .. } | BlockNode::Break { .. } | BlockNode::Unknown
                    ),
                    bounds: None,
                    pieces: Vec::new(),
                })
                .collect(),
        };
        COLLECTOR.with(|c| {
            if let Some(c) = c.borrow_mut().as_mut() {
                c.open.push((geometry, None));
            }
        });
        Self(true)
    }
}

impl Drop for ViewScope {
    fn drop(&mut self) {
        if !self.0 {
            return;
        }
        COLLECTOR.with(|c| {
            if let Some(c) = c.borrow_mut().as_mut()
                && let Some((geometry, _)) = c.open.pop()
            {
                c.done.push(geometry);
            }
        });
    }
}

/// `child`, the top-level block `ix` of a view, wrapped to report its bounds
/// and to have its text reported under it while an accessibility client is
/// active; `child` itself otherwise.
pub(super) fn block(ix: usize, child: AnyElement, window: &Window) -> AnyElement {
    if window.is_a11y_active() {
        A11yBlock { ix, child }.into_any_element()
    } else {
        child
    }
}

/// A layout-transparent wrapper: its child's layout, prepaint and paint, with
/// the child's bounds and laid-out text recorded as block `ix`'s.
pub(super) struct A11yBlock {
    ix: usize,
    child: AnyElement,
}

impl IntoElement for A11yBlock {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for A11yBlock {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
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
        let previous = COLLECTOR.with(|c| {
            let mut c = c.borrow_mut();
            let (geometry, current) = c.as_mut()?.open.last_mut()?;
            if let Some(block) = geometry.blocks.get_mut(self.ix) {
                block.bounds = Some(bounds);
            }
            Some(current.replace(self.ix))
        });
        self.child.prepaint(window, cx);
        if let Some(previous) = previous {
            COLLECTOR.with(|c| {
                if let Some(c) = c.borrow_mut().as_mut()
                    && let Some((_, current)) = c.open.last_mut()
                {
                    *current = previous;
                }
            });
        }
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
    }
}

/// An `Inline` laid out `text` as `layout` (after its prepaint): recorded in
/// the block being prepainted, when a collection runs.
pub(super) fn report_inline(text: &SharedString, layout: &TextLayout, window: &Window) {
    let in_block = COLLECTOR.with(|c| {
        c.borrow()
            .as_ref()
            .and_then(|c| c.open.last())
            .is_some_and(|(_, block)| block.is_some())
    });
    if !in_block || layout.len() != text.len() {
        return;
    }
    let bounds = layout.bounds();
    let glyphs = glyph_boxes(layout, window.text_style().text_align, bounds.size.width)
        .into_iter()
        .map(|glyph| (glyph.text, glyph.row, glyph.left, glyph.right))
        .collect();
    let piece = TextPiece {
        text: text.clone(),
        origin: bounds.origin,
        line_height: layout.line_height(),
        rows: rows(layout, text.len()),
        glyphs,
    };
    COLLECTOR.with(|c| {
        if let Some(c) = c.borrow_mut().as_mut()
            && let Some((geometry, Some(ix))) = c.open.last_mut()
            && let Some(block) = geometry.blocks.get_mut(*ix)
        {
            block.pieces.push(piece);
        }
    });
}

/// The rows of `layout` (of a text `len` bytes long): each row's bytes and
/// its number, the rows of each hard line split where it wraps, a line's
/// break kept at the end of its last row.
fn rows(layout: &TextLayout, len: usize) -> Vec<(Range<usize>, usize)> {
    let mut rows = Vec::new();
    let mut row = 0;
    let mut line_start = 0;
    let lines = layout.line_layouts();
    let count = lines.len();
    for (index, line) in lines.iter().enumerate() {
        let runs = &line.unwrapped_layout.runs;
        let mut starts = vec![0];
        starts.extend(line.wrap_boundaries.iter().filter_map(|boundary| {
            runs.get(boundary.run_ix)
                .and_then(|run| run.glyphs.get(boundary.glyph_ix))
                .map(|glyph| glyph.index)
        }));
        let line_end = line_start + line.len();
        let end = if index + 1 < count {
            (line_end + 1).min(len)
        } else {
            line_end.min(len)
        };
        for (r, start) in starts.iter().enumerate() {
            let from = (line_start + start).min(end);
            let to = starts
                .get(r + 1)
                .map_or(end, |next| (line_start + next).min(end));
            rows.push((from..to, row + r));
        }
        row += starts.len();
        line_start = line_end + 1;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px};

    fn piece(text: &str, rows: Vec<(Range<usize>, usize)>) -> TextPiece {
        // One glyph per byte, 10 px wide, each row starting at x = 0.
        let glyphs = rows
            .iter()
            .flat_map(|(range, row)| {
                range.clone().map(move |at| {
                    let x = px(10. * (at - range.start) as f32);
                    (at..at + 1, *row, x, x + px(10.))
                })
            })
            .filter(|(range, _, _, _)| text.as_bytes()[range.start] != b'\n')
            .collect();
        TextPiece {
            text: text.to_owned().into(),
            origin: point(px(100.), px(50.)),
            line_height: px(20.),
            rows,
            glyphs,
        }
    }

    fn block(pieces: Vec<TextPiece>) -> BlockGeometry {
        BlockGeometry {
            renders: true,
            bounds: None,
            pieces,
        }
    }

    fn runs(block: &BlockGeometry, range: Range<usize>) -> Vec<accesskit::Node> {
        block
            .text_runs(range, 2., |i| accesskit::NodeId(i as u64))
            .unwrap()
            .into_iter()
            .map(|(_, node)| node)
            .collect()
    }

    fn values(runs: &[accesskit::Node]) -> Vec<&str> {
        runs.iter().map(|run| run.value().unwrap()).collect()
    }

    #[test]
    fn a_wrapped_text_has_a_run_per_row() {
        // "hello big world" wrapped after "big ".
        let b = block(vec![piece(
            "hello big world",
            vec![(0..10, 0), (10..15, 1)],
        )]);
        let all = runs(&b, 0..15);
        assert_eq!(values(&all), ["hello big ", "world"]);
        assert_eq!(all[0].word_starts(), [6]);
        // The second row starts a word after the space that ended the first.
        assert_eq!(all[1].word_starts(), [0]);
        assert_eq!(all[0].character_lengths(), [1; 10]);
        // Physical pixels: 10 px glyphs at scale 2, the row 20 px tall at y 50.
        let bounds = all[1].bounds().unwrap();
        assert_eq!(
            (bounds.x0, bounds.y0, bounds.x1, bounds.y1),
            (200., 140., 300., 180.)
        );
        assert_eq!(
            all[1].character_positions().unwrap(),
            [0., 20., 40., 60., 80.]
        );
        assert_eq!(all[1].character_widths().unwrap(), [20.; 5]);
    }

    #[test]
    fn a_range_takes_its_part_of_each_row() {
        let b = block(vec![piece(
            "hello big world",
            vec![(0..10, 0), (10..15, 1)],
        )]);
        // "big wor": the end of row 0 and the start of row 1.
        let part = runs(&b, 6..13);
        assert_eq!(values(&part), ["big ", "wor"]);
        assert_eq!(part[0].word_starts(), [0]);
        assert_eq!(part[1].word_starts(), [0]);
        let x0 = part[0].bounds().unwrap().x0;
        assert_eq!(x0, 2. * (100. + 60.));
    }

    #[test]
    fn a_word_continuing_into_a_range_has_no_start_there() {
        // "foobar baz": a range from inside "foobar" doesn't start a word.
        let b = block(vec![piece("foobar baz", vec![(0..10, 0)])]);
        let tail = runs(&b, 3..10);
        assert_eq!(values(&tail), ["bar baz"]);
        assert_eq!(tail[0].word_starts(), [4]);
    }

    #[test]
    fn pieces_join_into_one_text() {
        let b = block(vec![
            piece("one ", vec![(0..4, 0)]),
            piece("two", vec![(0..3, 0)]),
        ]);
        assert_eq!(b.text(), "one two");
        let all = runs(&b, 0..7);
        assert_eq!(values(&all), ["one ", "two"]);
        assert_eq!(all[1].word_starts(), [0]);
    }

    #[test]
    fn a_hard_break_stays_at_the_end_of_its_row() {
        let b = block(vec![piece("ab\ncd", vec![(0..3, 0), (3..5, 1)])]);
        let all = runs(&b, 0..5);
        assert_eq!(values(&all), ["ab\n", "cd"]);
        // The break has no glyph: no width, where "b" ended.
        assert_eq!(all[0].character_widths().unwrap(), [20., 20., 0.]);
        assert_eq!(all[0].character_positions().unwrap(), [0., 20., 40.]);
    }

    #[test]
    fn a_long_row_continues_over_runs() {
        let text = "x".repeat(RUN_CHARACTERS + 3);
        let b = block(vec![piece(&text, vec![(0..text.len(), 0)])]);
        let all = b
            .text_runs(0..text.len(), 1., |i| accesskit::NodeId(i as u64))
            .unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].1.next_on_line(), Some(accesskit::NodeId(1)));
        assert_eq!(all[1].1.previous_on_line(), Some(accesskit::NodeId(0)));
        assert_eq!(all[1].1.value(), Some("xxx"));
    }

    #[test]
    fn characters_are_grapheme_clusters() {
        let text = "a\u{1f389} \u{11f}";
        let b = block(vec![piece(text, vec![(0..text.len(), 0)])]);
        let all = runs(&b, 0..text.len());
        assert_eq!(all[0].character_lengths(), [1, 4, 1, 2]);
        assert_eq!(all[0].word_starts(), [3]);
        // A range off a character boundary has no runs.
        assert!(
            b.text_runs(2..3, 1., |i| accesskit::NodeId(i as u64))
                .is_none()
        );
    }

    #[test]
    fn nothing_is_collected_outside_a_collection() {
        assert!(!collecting());
        let ((), geometry) = collect_text_geometry(|| assert!(collecting()));
        assert!(geometry.is_empty());
        assert!(!collecting());
        // A nested collection gets its own views, and puts the outer back.
        let ((), outer) = collect_text_geometry(|| {
            let ((), inner) = collect_text_geometry(|| ());
            assert!(inner.is_empty());
            assert!(collecting());
        });
        assert!(outer.is_empty());
    }
}
