//! A `white-space: pre` line drawn as Chromium draws it and selectable in
//! the window's text selection (U36c2q): the read-only diff's text cell
//! (DiffViewer.tsx:105, `<td className="whitespace-pre px-2">{l.text}</td>`,
//! in the table's `font-mono text-[12px] leading-5`).
//!
//! The kit's `SelectableText` (U12i) lays its text out with GPUI's
//! `StyledText`, which sets a tab at CoreText's stop (every 28 px). Chromium
//! sets it at the next stop of `tab-size: 8` (8 of the font's spaces, 57.6
//! px in Geist Mono 12px), counted from the line's start. So the text is
//! drawn by `claudius_gpui_theme::tab_text` (`TabText`, U36c2n: each piece
//! after a tab at that stop, every line whole in the cell's
//! `whitespace_nowrap`), and it takes part in the selection as the kit's
//! text does, through laid-out `StyledText`s that are never painted: one
//! per piece (the text up to and with a tab, then the rest), each placed
//! where `TabText` drew that piece. The kit hit-tests them, picks the words
//! of a double click in them, and copies their selected text joined, so a
//! tab copies as a tab. The selection is painted under the text from
//! `TabText`'s own x's: a selected tab is lit to its stop.
//!
//! Where it differs from the kit's text: a triple click selects the piece
//! under it (its text between two tabs), not the line, as the kit's unit
//! for three clicks is a run's own line (U36c2y); whether a drag's end
//! inside a tab takes it in is decided at the middle of CoreText's tab, not
//! of Chromium's.

use std::cell::RefCell;
use std::rc::Rc;

use claudius_gpui_theme::tab_text::{TabTextLayout, tab_text};
use gpui_kit::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, Corners, Edges, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, PaintQuad,
    ParentElement as _, Pixels, SharedString, Style, Styled as _, StyledText, Subscription,
    TextLayout, Window, div, point, px, transparent_black,
};

/// `text`, one line (no `\n`), at Chromium's tab stops and selectable,
/// `order` its place in the window selection's reading order (a drag
/// selects what lies between). The parent's text style draws it; a
/// `whitespace_nowrap` parent keeps it whole (`pre`), as the diff's cell
/// does: the pieces are placed on `TabText`'s first line.
pub struct SelectableTabText {
    id: ElementId,
    text: SharedString,
    order: u64,
}

impl SelectableTabText {
    /// The text `text`, its element id `id` (stable across frames: it keeps
    /// the selection).
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            order: 0,
        }
    }

    /// Places the text in the window selection's reading order.
    pub fn document_order(mut self, order: u64) -> Self {
        self.order = order;
        self
    }
}

/// The text cut after each tab, each piece with its first byte: what
/// `TabText` places piece by piece (`clamp::set_tabs`). An empty text is
/// one empty piece.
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

/// One piece as the selection sees it: laid out, never painted.
struct Piece {
    start: usize,
    text: SharedString,
    layout: TextLayout,
    element: AnyElement,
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
                    let refresh = handle.refresh_window_on_change(window, cx);
                    Retained {
                        handle,
                        copied: Rc::default(),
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
        let text = tab_text(self.text.clone());
        let layout = text.layout().clone();
        let mut drawn = text.into_any_element();
        let mut children = vec![drawn.request_layout(window, cx)];
        // The pieces: out of the flow, so they size nothing.
        let mut laid = Vec::new();
        for (start, piece) in pieces(&self.text) {
            let text = SharedString::from(piece.to_owned());
            let styled = StyledText::new(text.clone());
            let piece_layout = styled.layout().clone();
            let mut element = div()
                .absolute()
                .top_0()
                .left_0()
                .child(styled)
                .into_any_element();
            children.push(element.request_layout(window, cx));
            laid.push(Piece {
                start,
                text,
                layout: piece_layout,
                element,
            });
        }
        let id = window.request_layout(Style::default(), children, cx);
        (
            id,
            Laid {
                handle,
                copied,
                drawn,
                layout,
                pieces: laid,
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
        // Each piece where `TabText` drew it: its tab's stop.
        for piece in &mut laid.pieces {
            let x = laid.layout.x_for(0, piece.start).unwrap_or(0.);
            window.with_element_offset(point(px(x), px(0.)), |window| {
                piece.element.prepaint(window, cx);
            });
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
        let x = |index: usize| px(laid.layout.x_for(0, index).unwrap_or(0.));
        // Each piece's run covers what `TabText` drew of it, to the next
        // piece's start: a double click finds the piece under it there
        // (CoreText's own tab can end short of the stop or past it).
        let runs: Vec<TextSelectionRun> = laid
            .pieces
            .iter()
            .enumerate()
            .map(|(k, p)| {
                let right = laid
                    .pieces
                    .get(k + 1)
                    .map_or(bounds.right(), |next| bounds.left() + x(next.start));
                let span = Bounds::from_corners(
                    point(bounds.left() + x(p.start), bounds.top()),
                    point(right.max(bounds.left() + x(p.start)), bounds.bottom()),
                );
                TextSelectionRun::new(p.text.clone(), p.layout.clone(), span)
                    .with_document_order(self.order)
            })
            .collect();
        let projection = laid.handle.update_runs(&runs, cx);
        // The selected bytes of the line: the pieces' ranges are one run
        // left to right.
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
            let origin = laid.layout.origin().unwrap_or(bounds.origin);
            window.paint_quad(PaintQuad {
                bounds: Bounds::from_corners(
                    point(origin.x + x(range.start), origin.y),
                    point(origin.x + x(range.end), origin.y + laid.line_height),
                ),
                background: color.into(),
                corner_radii: Corners::default(),
                border_widths: Edges::default(),
                border_color: transparent_black(),
                border_style: BorderStyle::default(),
            });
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
