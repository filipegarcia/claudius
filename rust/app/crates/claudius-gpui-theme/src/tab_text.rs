//! Tab-aware styled text (U36c2j): [`tab_text`] / [`TabText`].
//!
//! GPUI's `StyledText` delegates tab layout to CoreText, which puts tab stops
//! every 28 px instead of CSS `tab-size: 8` (every 8 space advances from the
//! line's start, [`crate::clamp::tab_stop`]). [`TabText`] preserves
//! [`StyledText`]'s fast path when the text contains no `'\t'`, and otherwise
//! shapes each line with its [`HighlightStyle`] runs, wraps with Chromium's
//! 8-column tab advances ([`crate::clamp::line_advance`],
//! [`crate::clamp::wrap_line_by`]), splits around each `'\t'`, and paints each
//! piece at its 8-column stop.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, HighlightStyle, Hsla,
    InspectorElementId, IntoElement, LayoutId, Pixels, ShapedLine, SharedString, Size, Style,
    StyledText, TextAlign, TextLayout, TextRun, TextStyle, WhiteSpace, Window, fill, point, px,
    size,
};

use crate::clamp::{line_advance, tab_stop, wrap_line_by};

/// Creates a tab-aware styled text element (`tab-size: 8`, U36c2j).
///
/// When `text` contains no `'\t'`, this delegates directly to GPUI's
/// `StyledText` with zero extra shaping or allocation.
pub fn tab_text(text: impl Into<SharedString>) -> TabText {
    TabText::new(text)
}

/// A tab-aware drop-in for GPUI's `StyledText` in `pre` / `pre-wrap` / code
/// boxes (U36c2j).
pub struct TabText {
    inner: Inner,
    layout: TabTextLayout,
}

enum Inner {
    Plain(StyledText),
    Tabbed {
        text: SharedString,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
    },
}

impl TabText {
    /// Creates a new [`TabText`] from `text`.
    pub fn new(text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if !text.contains('\t') {
            let styled = StyledText::new(text);
            let layout = TabTextLayout(Rc::new(RefCell::new(LayoutState::Plain(
                styled.layout().clone(),
            ))));
            Self {
                inner: Inner::Plain(styled),
                layout,
            }
        } else {
            let layout = TabTextLayout(Rc::new(RefCell::new(LayoutState::Tabbed(Rc::new(
                RefCell::new(None),
            )))));
            Self {
                inner: Inner::Tabbed {
                    text,
                    highlights: Vec::new(),
                },
                layout,
            }
        }
    }

    /// Applies highlight styles over byte ranges of the text, matching
    /// [`StyledText::with_highlights`].
    pub fn with_highlights(
        mut self,
        highlights: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    ) -> Self {
        match &mut self.inner {
            Inner::Plain(styled) => {
                let s = std::mem::replace(styled, StyledText::new(SharedString::default()));
                *styled = s.with_highlights(highlights);
                // Re-bind the layout handle in case `with_highlights` replaced it.
                *self.layout.0.borrow_mut() = LayoutState::Plain(styled.layout().clone());
            }
            Inner::Tabbed { highlights: h, .. } => {
                h.extend(highlights);
            }
        }
        self
    }

    /// Handle to the layout produced on the last frame (useful for tests and
    /// geometry inspection).
    pub fn layout(&self) -> &TabTextLayout {
        &self.layout
    }
}

/// Layout information recorded by [`TabText`] on its last layout pass.
#[derive(Clone, Default)]
pub struct TabTextLayout(Rc<RefCell<LayoutState>>);

#[derive(Default)]
enum LayoutState {
    #[default]
    Empty,
    Plain(TextLayout),
    Tabbed(Rc<RefCell<Option<TabbedLayout>>>),
}

impl TabTextLayout {
    /// Whether this element took the tab-aware layout path (`text.contains('\t')`).
    pub fn has_tabs(&self) -> bool {
        matches!(&*self.0.borrow(), LayoutState::Tabbed(_))
    }

    /// The laid-out text lines joined by `'\n'`. `None` before the first layout.
    pub fn text(&self) -> Option<String> {
        match &*self.0.borrow() {
            LayoutState::Empty => None,
            LayoutState::Plain(tl) => Some(tl.wrapped_text()),
            LayoutState::Tabbed(t) => t.borrow().as_ref().map(|l| l.text.clone()),
        }
    }

    /// Number of laid-out visual lines. `None` before the first layout.
    pub fn line_count(&self) -> Option<usize> {
        match &*self.0.borrow() {
            LayoutState::Empty => None,
            LayoutState::Plain(tl) => Some(tl.wrapped_text().split('\n').count()),
            LayoutState::Tabbed(t) => t.borrow().as_ref().map(|l| l.lines.len()),
        }
    }

    /// Width of visual line `line` in pixels. `None` before layout or out of
    /// bounds.
    pub fn line_width(&self, line: usize) -> Option<f32> {
        match &*self.0.borrow() {
            LayoutState::Empty | LayoutState::Plain(_) => None,
            LayoutState::Tabbed(t) => t
                .borrow()
                .as_ref()?
                .lines
                .get(line)
                .map(|l| f32::from(l.width)),
        }
    }

    /// X position (px from line start, before `text-align`) of byte `index` on
    /// visual line `line`. `None` before layout or out of bounds.
    pub fn x_for(&self, line: usize, index: usize) -> Option<f32> {
        match &*self.0.borrow() {
            LayoutState::Empty | LayoutState::Plain(_) => None,
            LayoutState::Tabbed(t) => t
                .borrow()
                .as_ref()?
                .lines
                .get(line)
                .map(|l| f32::from(l.x_for_index(index))),
        }
    }

    /// Number of highlighted tab background fills recorded on visual line `line`.
    pub fn tab_fill_count(&self, line: usize) -> Option<usize> {
        match &*self.0.borrow() {
            LayoutState::Empty | LayoutState::Plain(_) => None,
            LayoutState::Tabbed(t) => t
                .borrow()
                .as_ref()?
                .lines
                .get(line)
                .map(|l| l.tab_fills.len()),
        }
    }

    /// Reported element size from the last layout pass.
    pub fn size(&self) -> Option<Size<Pixels>> {
        match &*self.0.borrow() {
            LayoutState::Empty => None,
            LayoutState::Plain(tl) => Some(tl.bounds().size),
            LayoutState::Tabbed(t) => t.borrow().as_ref().map(|l| l.size),
        }
    }
}

struct TabbedLayout {
    lines: Vec<DrawnLine>,
    line_height: Pixels,
    text: String,
    size: Size<Pixels>,
}

struct TabFill {
    x: Pixels,
    width: Pixels,
    color: Hsla,
}

struct DrawnLine {
    pieces: Vec<(Pixels, usize, ShapedLine)>,
    tab_fills: Vec<TabFill>,
    width: Pixels,
}

impl DrawnLine {
    fn x_for_index(&self, index: usize) -> Pixels {
        let k = self
            .pieces
            .partition_point(|(_, start, _)| *start <= index)
            .max(1);
        let (x, start, piece) = &self.pieces[k - 1];
        *x + piece.x_for_index(index - start)
    }
}

/// Builds `TextRun`s covering `slice_range` of the full text, merging `base`
/// with any overlapping `highlights`.
pub fn runs_for_slice(
    slice_range: Range<usize>,
    base: &TextStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> Vec<TextRun> {
    if slice_range.is_empty() {
        return Vec::new();
    }
    if highlights.is_empty() {
        return vec![base.to_run(slice_range.len())];
    }
    let mut pts = Vec::with_capacity(2 + highlights.len() * 2);
    pts.push(slice_range.start);
    pts.push(slice_range.end);
    for (r, _) in highlights {
        let s = r.start.max(slice_range.start);
        let e = r.end.min(slice_range.end);
        if s < e {
            pts.push(s);
            pts.push(e);
        }
    }
    pts.sort_unstable();
    pts.dedup();
    let mut out = Vec::with_capacity(pts.len().saturating_sub(1));
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let mut style = base.clone();
        for (r, hl) in highlights {
            if r.start <= a && b <= r.end {
                style = style.highlight(*hl);
            }
        }
        out.push(style.to_run(b - a));
    }
    out
}

fn tab_background(
    byte_offset: usize,
    base: &TextStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> Option<Hsla> {
    let mut style = base.clone();
    for (r, hl) in highlights {
        if r.start <= byte_offset && byte_offset < r.end {
            style = style.highlight(*hl);
        }
    }
    style.background_color
}

fn set_tabs_styled(
    line: ShapedLine,
    line_start_in_text: usize,
    space: f32,
    base: &TextStyle,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> DrawnLine {
    let text = line.text.clone();
    if !text.contains('\t') {
        let width = line.width();
        return DrawnLine {
            pieces: vec![(px(0.), 0, line)],
            tab_fills: Vec::new(),
            width,
        };
    }
    let x = |i: usize| f32::from(line.x_for_index(i));
    let mut pieces = Vec::new();
    let mut tab_fills = Vec::new();
    let mut rest = line.clone();
    let (mut at, mut pen) = (0usize, 0.0f32);
    for (t, _) in text.match_indices('\t') {
        let (head, after_head) = rest.split_at(t - at);
        let (_, tail) = after_head.split_at(1);
        pieces.push((px(pen), at, head));
        let pen_before = pen + x(t) - x(at);
        let next_pen = tab_stop(pen_before, space);
        if let Some(color) = tab_background(line_start_in_text + t, base, highlights)
            && next_pen > pen_before
        {
            tab_fills.push(TabFill {
                x: px(pen_before),
                width: px(next_pen - pen_before),
                color,
            });
        }
        pen = next_pen;
        rest = tail;
        at = t + 1;
    }
    let width = px(pen) + rest.width();
    pieces.push((px(pen), at, rest));
    DrawnLine {
        pieces,
        tab_fills,
        width,
    }
}

struct Font {
    style: TextStyle,
    size: Pixels,
    line_height: Pixels,
}

fn layout_tabbed(
    text: &SharedString,
    highlights: &[(Range<usize>, HighlightStyle)],
    font: &Font,
    width: Option<Pixels>,
    window: &mut Window,
) -> TabbedLayout {
    let Font {
        style,
        size: font_size,
        line_height,
    } = font;
    let (font_size, line_height) = (*font_size, *line_height);
    let wrap_width = width.filter(|_| style.white_space == WhiteSpace::Normal);
    let ts = window.text_system().clone();
    let space = f32::from(
        ts.shape_line(SharedString::from(" "), font_size, &[style.to_run(1)], None)
            .width(),
    );
    let shape = |s: &str, range: Range<usize>| {
        let runs = runs_for_slice(range, style, highlights);
        ts.shape_line(SharedString::from(s.to_owned()), font_size, &runs, None)
    };

    let mut lines = Vec::new();
    let mut drawn_text = Vec::new();
    let mut max_w = px(0.);
    let mut at = 0usize;

    for hard in text.split('\n') {
        let hard_range = at..at + hard.len();
        let whole = shape(hard, hard_range.clone());
        if let Some(w) = wrap_width {
            let x = |i: usize| f32::from(whole.x_for_index(i));
            let visual = wrap_line_by(hard, f32::from(w), |r| line_advance(hard, r, x, space));
            for (r, _) in visual {
                let drawn = if r.start == 0 && r.end == hard.len() {
                    drawn_text.push(hard.to_owned());
                    set_tabs_styled(whole.clone(), at, space, style, highlights)
                } else {
                    let body = hard[r.clone()].trim_end_matches([' ', '\t']);
                    let slice_start = at + r.start;
                    let slice_end = slice_start + body.len();
                    drawn_text.push(body.to_owned());
                    set_tabs_styled(
                        shape(body, slice_start..slice_end),
                        slice_start,
                        space,
                        style,
                        highlights,
                    )
                };
                max_w = max_w.max(drawn.width);
                lines.push(drawn);
            }
        } else {
            drawn_text.push(hard.to_owned());
            let drawn = set_tabs_styled(whole, at, space, style, highlights);
            max_w = max_w.max(drawn.width);
            lines.push(drawn);
        }
        at += hard.len() + 1;
    }

    let mut reported_w = max_w.ceil();
    if let Some(w) = wrap_width {
        reported_w = reported_w.min(w);
    }
    let size = Size {
        width: reported_w,
        height: line_height * lines.len() as f32,
    };

    TabbedLayout {
        lines,
        line_height,
        text: drawn_text.join("\n"),
        size,
    }
}

impl Element for TabText {
    type RequestLayoutState = Option<<StyledText as Element>::RequestLayoutState>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        match &mut self.inner {
            Inner::Plain(styled) => {
                let (layout_id, state) = styled.request_layout(id, inspector_id, window, cx);
                (layout_id, Some(state))
            }
            Inner::Tabbed { text, highlights } => {
                let style = window.text_style();
                let font_size = style.font_size.to_pixels(window.rem_size());
                let line_height = window.pixel_snap(
                    style
                        .line_height
                        .to_pixels(font_size.into(), window.rem_size()),
                );
                let font = Font {
                    style,
                    size: font_size,
                    line_height,
                };
                let text = text.clone();
                let highlights = highlights.clone();
                let slot = match &*self.layout.0.borrow() {
                    LayoutState::Tabbed(s) => s.clone(),
                    _ => unreachable!("Tabbed inner always has Tabbed layout state"),
                };
                let layout_id = window.request_measured_layout(
                    Style::default(),
                    move |known, available, window, _cx| {
                        let width = known.width.or(match available.width {
                            AvailableSpace::Definite(w) => Some(w),
                            _ => None,
                        });
                        let layout = layout_tabbed(&text, &highlights, &font, width, window);
                        let size = layout.size;
                        slot.replace(Some(layout));
                        size
                    },
                );
                (layout_id, None)
            }
        }
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Inner::Plain(styled) = &mut self.inner {
            let state = request_layout
                .as_mut()
                .expect("Plain TabText has request_layout state");
            styled.prepaint(id, inspector_id, bounds, state, window, cx);
        }
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        match &mut self.inner {
            Inner::Plain(styled) => {
                let req = request_layout
                    .as_mut()
                    .expect("Plain TabText has request_layout state");
                styled.paint(id, inspector_id, bounds, req, prepaint, window, cx);
            }
            Inner::Tabbed { .. } => {
                let slot = match &*self.layout.0.borrow() {
                    LayoutState::Tabbed(s) => s.clone(),
                    _ => return,
                };
                let state = slot.borrow();
                let Some(l) = state.as_ref() else {
                    return;
                };
                let align = window.text_style().text_align;
                let mut origin = bounds.origin;
                for line in &l.lines {
                    let free = bounds.size.width - line.width;
                    let offset = match align {
                        TextAlign::Left => px(0.),
                        TextAlign::Center => free / 2.,
                        TextAlign::Right => free,
                    };
                    for tab_fill in &line.tab_fills {
                        let rect = Bounds::new(
                            point(origin.x + offset + tab_fill.x, origin.y),
                            size(tab_fill.width, l.line_height),
                        );
                        window.paint_quad(fill(rect, tab_fill.color));
                    }
                    for (x, _, piece) in &line.pieces {
                        if !piece.text.is_empty() {
                            let at = point(origin.x + offset + *x, origin.y);
                            piece
                                .paint(at, l.line_height, TextAlign::Left, None, window, cx)
                                .ok();
                        }
                    }
                    origin.y += l.line_height;
                }
            }
        }
    }
}

impl IntoElement for TabText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::Hsla;

    use super::*;

    #[test]
    fn runs_for_slice_no_highlights_returns_single_run() {
        let base = TextStyle::default();
        let runs = runs_for_slice(0..5, &base, &[]);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len, 5);
    }

    #[test]
    fn runs_for_slice_empty_returns_empty() {
        let base = TextStyle::default();
        assert!(runs_for_slice(3..3, &base, &[]).is_empty());
    }

    #[test]
    fn runs_for_slice_splits_across_tab_and_preserves_colors() {
        let base = TextStyle::default();
        let hl_color = Hsla {
            h: 0.5,
            s: 0.8,
            l: 0.5,
            a: 1.0,
        };
        let bg_color = Hsla {
            h: 0.1,
            s: 0.9,
            l: 0.6,
            a: 1.0,
        };
        let hl = HighlightStyle {
            color: Some(hl_color),
            background_color: Some(bg_color),
            ..Default::default()
        };
        // Full text: "ab\tcd" (len 5), highlight covers "b\tc" (1..4).
        let runs = runs_for_slice(0..5, &base, &[(1..4, hl)]);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].len, 1);
        assert_eq!(runs[0].background_color, None);
        assert_eq!(runs[1].len, 3);
        assert_eq!(runs[1].color, hl_color);
        assert_eq!(runs[1].background_color, Some(bg_color));
        assert_eq!(runs[2].len, 1);
        assert_eq!(runs[2].background_color, None);
    }

    #[test]
    fn runs_for_slice_clamps_highlights_to_subslice() {
        let base = TextStyle::default();
        let bg = Hsla {
            h: 0.2,
            s: 0.5,
            l: 0.5,
            a: 1.0,
        };
        let hl = HighlightStyle {
            background_color: Some(bg),
            ..Default::default()
        };
        // Highlight spans 2..10, slice is 4..8.
        let runs = runs_for_slice(4..8, &base, &[(2..10, hl)]);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].len, 4);
        assert_eq!(runs[0].background_color, Some(bg));
    }
}
