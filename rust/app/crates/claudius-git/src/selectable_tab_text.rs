//! `white-space: pre` / `pre-wrap` text drawn as Chromium draws it and
//! selectable in the window's text selection (U36c2q, U36c2aa):
//! - the read-only diff's text cell (DiffViewer.tsx:105, `<td
//!   className="whitespace-pre px-2">{l.text}</td>`, in `font-mono text-[12px]
//!   leading-5`);
//! - the Git console's output (GitConsole.tsx:378-380, `<pre className="mt-0.5
//!   whitespace-pre-wrap break-words text-[11px]">`).
//!
//! The kit's `SelectableText` (U12i) lays its text out with GPUI's
//! `StyledText`, which sets a tab at CoreText's stop (every 28 px), wraps
//! with GPUI's breaker instead of Blink's, and draws an extra line after a
//! trailing `\n`. Chromium sets a tab at the next stop of `tab-size: 8` (8
//! of the font's spaces: 57.6 px in Geist Mono 12px, 52.8 px in 11px),
//! counted from each visual line's start. So the text is drawn by
//! `claudius_gpui_theme::tab_text` (`TabText`, U36c2n: each piece after a tab
//! at that stop, wrapping with Blink's breaker and optional `.break_words()`
//! in a `whitespace_normal` box, whole in `whitespace_nowrap`, and dropping
//! the final `\n`), and it takes part in the selection as the kit's text does,
//! through laid-out `StyledText`s that are never painted: one per piece per
//! visual line (the text up to and with a tab, then the rest), each placed
//! where `TabText` drew that piece. The kit hit-tests them, picks the words
//! of a double click in them, and copies the selected byte span of the source
//! text (keeping tabs and hard `\n`s and adding none at soft wraps). The
//! selection is painted under the text from `TabText`'s own visual lines and
//! x's: a selected tab is lit to its stop.
//!
//! Where it differs from the kit's text: a triple click selects the piece
//! under it (its text between two tabs on that visual line), not the whole
//! line, as the kit's unit for three clicks is a run's own line (U36c2y);
//! whether a drag's end inside a tab takes it in is decided at the middle of
//! CoreText's tab, not of Chromium's.

use std::cell::RefCell;
use std::rc::Rc;

use claudius_gpui_theme::tab_text::{TabText, TabTextLayout, tab_text};
use gpui_kit::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use gpui_kit::{
    AnyElement, App, AvailableSpace, BorderStyle, Bounds, Corners, Edges, Element, ElementId,
    GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, PaintQuad,
    ParentElement as _, Pixels, SharedString, Style, Styled as _, StyledText, Subscription,
    TextLayout, Window, div, point, px, size, transparent_black,
};

/// `text` at Chromium's tab stops and line breaks, selectable in the window's
/// selection (`order` its place in reading order). The parent's text style
/// draws it: `whitespace_nowrap` keeps each line whole (`pre`), as the diff's
/// cell does; `whitespace_normal` wraps (`pre-wrap`), with [`Self::break_words`]
/// for `overflow-wrap: break-word` (`break-words`), as the Git console does.
pub struct SelectableTabText {
    id: ElementId,
    text: SharedString,
    order: u64,
    tab: Option<TabText>,
    layout: TabTextLayout,
}

impl SelectableTabText {
    /// The text `text`, its element id `id` (stable across frames: it keeps
    /// the selection).
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        let tab = tab_text(text.clone());
        let layout = tab.layout().clone();
        Self {
            id: id.into(),
            text,
            order: 0,
            tab: Some(tab),
            layout,
        }
    }

    /// Places the text in the window selection's reading order.
    pub fn document_order(mut self, order: u64) -> Self {
        self.order = order;
        self
    }

    /// Sets `overflow-wrap: break-word` (Tailwind's `break-words`) on the
    /// underlying [`TabText`].
    pub fn break_words(mut self) -> Self {
        if let Some(tab) = self.tab.take() {
            self.tab = Some(tab.break_words());
        }
        self
    }

    /// Handle to the underlying [`TabTextLayout`] of the last frame.
    pub fn layout(&self) -> &TabTextLayout {
        &self.layout
    }
}

/// A visual line cut after each tab, each piece with its first byte in the
/// line: what `TabText` places piece by piece (`clamp::set_tabs`). An empty
/// line is one empty piece.
pub fn pieces(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut at = 0;
    for piece in text.split_inclusive('\t') {
        out.push((at, piece));
        at += piece.len();
    }
    if out.is_empty() {
        out.push((0, ""));
    }
    out
}

/// What the element keeps between frames: its participant in the window's
/// selection, and the text it last gave the copy.
struct Retained {
    handle: TextSelectionHandle,
    copied: Rc<RefCell<Option<String>>>,
    // A drag changes the selection without a frame of its own.
    _refresh: Subscription,
}

/// One piece on a visual line as the selection sees it: laid out, never painted.
struct Piece {
    row: usize,
    start: usize,
    local_start: usize,
    local_end: usize,
    text: SharedString,
    layout: TextLayout,
}

#[doc(hidden)]
pub struct Laid {
    handle: TextSelectionHandle,
    copied: Rc<RefCell<Option<String>>>,
    drawn: AnyElement,
    layout: TabTextLayout,
    pieces: Vec<Piece>,
    line_height: Pixels,
}

impl IntoElement for SelectableTabText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for SelectableTabText {
    type RequestLayoutState = Laid;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Laid) {
        let (handle, copied) = window.with_element_state(
            global_id.expect("SelectableTabText has an id"),
            |retained: Option<Retained>, window| {
                let retained = retained.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new(self.text.clone(), cx);
                    let copied: Rc<RefCell<Option<String>>> = Rc::default();
                    let copied_for_copy = copied.clone();
                    handle.copy_with(
                        move |_| copied_for_copy.borrow().clone().unwrap_or_default(),
                        cx,
                    );
                    let refresh = handle.refresh_window_on_change(window, cx);
                    Retained {
                        handle,
                        copied,
                        _refresh: refresh,
                    }
                });
                ((retained.handle.clone(), retained.copied.clone()), retained)
            },
        );
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.pixel_snap(
            style
                .line_height
                .to_pixels(font_size.into(), window.rem_size()),
        );
        // The text as drawn: in the flow, it sizes the element.
        let mut drawn = self
            .tab
            .take()
            .expect("SelectableTabText laid out once")
            .into_any_element();
        let child = drawn.request_layout(window, cx);
        let id = window.request_layout(Style::default(), [child], cx);
        (
            id,
            Laid {
                handle,
                copied,
                drawn,
                layout: self.layout.clone(),
                pieces: Vec::new(),
                line_height,
            },
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        laid.drawn.prepaint(window, cx);
        let origin = laid.layout.origin().unwrap_or(bounds.origin);
        let lines = laid.layout.lines().unwrap_or_default();
        laid.pieces.clear();
        let max_space = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        // Each piece on each visual line, laid out and prepainted where
        // `TabText` drew it (never painted): out of the flow, so it sizes
        // nothing, and `whitespace_nowrap` so GPUI never wraps inside a piece.
        for (row, line_range) in lines.iter().enumerate() {
            let line_text = &self.text[line_range.clone()];
            let y = origin.y + laid.line_height * row;
            for (local_start, piece) in pieces(line_text) {
                let text = SharedString::from(piece.to_owned());
                let styled = StyledText::new(text.clone());
                let piece_layout = styled.layout().clone();
                let x = laid.layout.x_for(row, local_start).unwrap_or(0.);
                let mut element = div().whitespace_nowrap().child(styled).into_any_element();
                element.prepaint_as_root(point(origin.x + px(x), y), max_space, window, cx);
                laid.pieces.push(Piece {
                    row,
                    start: line_range.start + local_start,
                    local_start,
                    local_end: local_start + piece.len(),
                    text,
                    layout: piece_layout,
                });
            }
        }
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&laid.handle, window, cx);
        laid.handle.register(registration, window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        _: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let origin = laid.layout.origin().unwrap_or(bounds.origin);
        let x = |row: usize, index: usize| px(laid.layout.x_for(row, index).unwrap_or(0.));
        // Each piece's run covers what `TabText` drew of it, to the next
        // piece's start on the same visual line (or the right edge of the
        // line / box for the last piece): a double click finds the piece under
        // it there (CoreText's own tab can end short of the stop or past it).
        let runs: Vec<TextSelectionRun> = laid
            .pieces
            .iter()
            .enumerate()
            .map(|(k, p)| {
                let top = origin.y + laid.line_height * p.row;
                let bottom = top + laid.line_height;
                let left = origin.x + x(p.row, p.local_start);
                let right = match laid.pieces.get(k + 1) {
                    Some(next) if next.row == p.row => origin.x + x(p.row, next.local_start),
                    _ => (origin.x + x(p.row, p.local_end)).max(bounds.right()),
                };
                let span = Bounds::from_corners(point(left, top), point(right.max(left), bottom));
                TextSelectionRun::new(p.text.clone(), p.layout.clone(), span)
                    .with_document_order(self.order)
            })
            .collect();
        let projection = laid.handle.update_runs(&runs, cx);
        // The selected bytes of the source text: spanning from the earliest
        // selected piece byte to the latest keeps hard `\n`s between lines and
        // adds none at soft wraps.
        let selected = laid
            .pieces
            .iter()
            .zip(projection.ranges())
            .filter_map(|(p, r)| {
                let r = r.as_ref().filter(|r| !r.is_empty())?;
                Some(p.start + r.start..p.start + r.end)
            })
            .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end));
        // As the kit's `SelectableText`: a frame more when what the text
        // gives the copy changes.
        let participates =
            laid.handle.snapshot(cx).is_some() || laid.handle.has_local_selection(cx);
        let copy = participates.then(|| {
            selected
                .clone()
                .map_or_else(String::new, |r| self.text[r].to_owned())
        });
        if *laid.copied.borrow() != copy {
            *laid.copied.borrow_mut() = copy;
            window.refresh();
        }
        if let Some(range) = selected {
            let color = gpui_kit::base::Theme::global(cx).tokens.colors.selection;
            let lines = laid.layout.lines().unwrap_or_default();
            for (row, line_range) in lines.iter().enumerate() {
                let s = range.start.max(line_range.start);
                let e = range.end.min(line_range.end);
                if s >= e {
                    continue;
                }
                let y0 = origin.y + laid.line_height * row;
                let x0 = x(row, s - line_range.start);
                let x1 = x(row, e - line_range.start);
                window.paint_quad(PaintQuad {
                    bounds: Bounds::from_corners(
                        point(origin.x + x0, y0),
                        point(origin.x + x1, y0 + laid.line_height),
                    ),
                    background: color.into(),
                    corner_radii: Corners::default(),
                    border_widths: Edges::default(),
                    border_color: transparent_black(),
                    border_style: BorderStyle::default(),
                });
            }
        }
        laid.drawn.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::pieces;

    #[test]
    fn a_line_is_cut_after_each_tab() {
        assert_eq!(pieces(""), [(0, "")]);
        assert_eq!(pieces("abc"), [(0, "abc")]);
        assert_eq!(
            pieces("ab\tcd\t\tef"),
            [(0, "ab\t"), (3, "cd\t"), (6, "\t"), (7, "ef")]
        );
        // A trailing tab ends the last piece: nothing after it to select.
        assert_eq!(pieces("a\t"), [(0, "a\t")]);
    }
}
