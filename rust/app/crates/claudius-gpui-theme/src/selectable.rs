//! Read-only text the user can select and copy, as every text of a web page is
//! (GF269): [`selectable`] for a plain text, [`SelectableTabText`] for a
//! `<pre>`'s. Both take their place in reading order by where they are painted,
//! with the Markdown around them.
//!
//! [`SelectableTabText`] is `white-space: pre` / `pre-wrap` text drawn as Chromium draws it and
//! selectable in the window's text selection (U36c2q, U36c2aa):
//! - the read-only diff's text cell (DiffViewer.tsx:105, `<td
//!   className="whitespace-pre px-2">{l.text}</td>`, in `font-mono text-[12px]
//!   leading-5`);
//! - the Git console's output (GitConsole.tsx:378-380, `<pre className="mt-0.5
//!   whitespace-pre-wrap break-words text-[11px]">`).
//!
//! The kit's `SelectableText` (U12i) lays its text out with GPUI's
//! `StyledText`, which wraps with GPUI's breaker instead of Blink's, draws an
//! extra line after a trailing `\n`, and counts a tab's stop from the hard
//! line's start. Chromium sets a tab at the next stop of `tab-size: 8` (8 of
//! the font's spaces: 57.6 px in Geist Mono 12px, 52.8 px in 11px), counted
//! from each visual line's start. So the text is drawn by
//! `claudius_gpui_theme::tab_text` (`TabText`, U36c2n: each piece after a tab
//! at that stop, wrapping with Blink's breaker and optional `.break_words()`
//! in a `whitespace_normal` box, whole in `whitespace_nowrap`, and dropping
//! the final `\n`), and it takes part in the selection as the kit's text does,
//! through laid-out `StyledText`s that are never painted: one per visual line,
//! placed where `TabText` drew that line. Since U36c2r GPUI's own layout sets
//! a tab at Chromium's stop (the vendored gpui-pre's `apply_tab_stops`),
//! counted from the run's start, which is the visual line's start, so each
//! run's glyphs sit where `TabText` drew them. The kit hit-tests them (a
//! drag's end inside a tab takes it in past the middle of Chromium's tab),
//! picks the words of a double click in them (on a tab's blank span: the tab,
//! with the whitespace around it; a word `break-words` split across visual
//! lines whole, from either part, U36c2y3a, as each visual line that goes on
//! from the one before is marked `with_soft_wrap_before`), and copies the
//! selected byte span of the source text (keeping tabs and hard `\n`s and
//! adding none at soft wraps). A triple click selects the whole hard line
//! under it, as Chromium selects a paragraph (U36c2y; in a wrapping box, as
//! the Git console's, across its visual lines, U36c2y1): each of its runs
//! carries the carets at the hard line's two ends (`with_triple_click_edges`;
//! both builders are added by the vendored gpui-base, see
//! `rust/app/vendor/README.md`). In the console it takes in the line's `\n`,
//! the output's last line too, where Chromium's runs on to the next entry or
//! the prompt (U36c2y3, `rust/scripts/git-console-selection.test.mjs`). The
//! selection is painted under the text from `TabText`'s own visual lines and
//! x's: a selected tab is lit to its stop.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use crate::tab_text::{TabText, TabTextLayout, tab_text};
use gpui_kit::base::{
    SelectableText, TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun,
};
use gpui_kit::{
    AnyElement, App, AvailableSpace, BorderStyle, Bounds, ClickEvent, Corners, Edges, Element,
    ElementId, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId,
    PaintQuad, ParentElement as _, Pixels, SharedString, Style, Styled as _, StyledText,
    Subscription, TextLayout, Window, div, point, px, size, transparent_black,
};

/// `text` in the window's selection, drawn in the parent's text style. `id` is
/// its own among its siblings (it keeps the selection between frames).
pub fn selectable(id: impl Into<ElementId>, text: impl Into<SharedString>) -> SelectableText {
    SelectableText::new(id, text).in_paint_order()
}

/// [`selectable`] for a text that `truncate()` cuts at its box's edge: a
/// selection that reaches the ellipsis copies the rest of the text too, as in
/// a browser.
pub fn selectable_line(id: impl Into<ElementId>, text: impl Into<SharedString>) -> SelectableLine {
    let text = text.into();
    SelectableLine {
        id: id.into(),
        styled: StyledText::new(text.clone()),
        text,
        before: None,
    }
}

/// Whether `event` ends a drag that selected a text: a row whose text can be
/// selected leaves such a click alone.
pub fn dragged(event: &ClickEvent, window: &mut Window, cx: &mut App) -> bool {
    match event {
        ClickEvent::Mouse(e) => {
            e.down.position != e.up.position && TextSelection::has_selection(window, cx)
        }
        _ => false,
    }
}

/// The bytes of `text` that `selected`, a range of what is `shown` of it,
/// stands for.
fn cut_range(text: &str, shown: &str, selected: Range<usize>) -> Range<usize> {
    if text == shown {
        return selected;
    }
    let kept = shown.strip_suffix('\u{2026}').unwrap_or(shown).len();
    let end = if selected.end > kept {
        text.len()
    } else {
        selected.end
    };
    selected.start.min(kept)..end
}

/// See [`selectable_line`].
pub struct SelectableLine {
    id: ElementId,
    text: SharedString,
    styled: StyledText,
    before: Option<(SharedString, TextLayout)>,
}

impl SelectableLine {
    /// The line goes on from `text`, an unselectable [`StyledText`] drawn just
    /// before it whose layout is `layout` (a path cut in its middle): the two
    /// are one text to the selection.
    pub fn after(mut self, text: impl Into<SharedString>, layout: TextLayout) -> Self {
        self.before = Some((text.into(), layout));
        self
    }

    fn whole(&self) -> SharedString {
        match &self.before {
            Some((before, _)) => format!("{before}{}", self.text).into(),
            None => self.text.clone(),
        }
    }
}

impl IntoElement for SelectableLine {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for SelectableLine {
    type RequestLayoutState = (TextSelectionHandle, Rc<RefCell<Option<String>>>);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = retained(
            id.expect("SelectableLine has an id"),
            &self.whole(),
            window,
            cx,
        );
        let (layout, ()) = self.styled.request_layout(id, inspector, window, cx);
        (layout, state)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (handle, _): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.styled
            .prepaint(id, inspector, bounds, &mut (), window, cx);
        let mut texts = vec![bounds];
        if let Some((_, before)) = &self.before {
            texts.insert(0, before.bounds());
        }
        let bounds = texts.iter().fold(bounds, |all, b| all.union(b));
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox, bounds)
            .with_text_bounds(texts)
            .with_rendered_element(handle, window, cx)
            .in_paint_order();
        handle.register(registration, window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (handle, copied): &mut Self::RequestLayoutState,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut parts = vec![(self.text.clone(), self.styled.layout().clone(), bounds)];
        if let Some((text, layout)) = &self.before {
            parts.insert(0, (text.clone(), layout.clone(), layout.bounds()));
        }
        let runs: Vec<_> = (parts.iter())
            .map(|(_, layout, bounds)| {
                TextSelectionRun::new(layout.text(), layout.clone(), *bounds)
            })
            .collect();
        let projection = handle.update_runs(&runs, cx);
        let selected: Vec<_> = (projection.ranges().iter())
            .map(|r| r.clone().filter(|r| !r.is_empty()))
            .collect();
        let participates = handle.snapshot(cx).is_some() || handle.has_local_selection(cx);
        let copy = participates.then(|| {
            let mut copy = String::new();
            for ((text, layout, _), r) in parts.iter().zip(&selected) {
                if let Some(r) = r {
                    copy.push_str(&text[cut_range(text, &layout.text(), r.clone())]);
                }
            }
            copy
        });
        if *copied.borrow() != copy {
            *copied.borrow_mut() = copy;
            window.refresh();
        }
        let color = gpui_kit::base::Theme::global(cx).tokens.colors.selection;
        for ((_, layout, _), range) in parts.iter().zip(&selected) {
            if let Some(range) = range
                && let (Some(start), Some(end)) = (
                    layout.position_for_index(range.start),
                    layout.position_for_index(range.end),
                )
            {
                window.paint_quad(gpui_kit::fill(
                    Bounds::from_corners(start, point(end.x, end.y + layout.line_height())),
                    color,
                ));
            }
        }
        self.styled
            .paint(id, inspector, bounds, &mut (), &mut (), window, cx);
    }
}

/// The selection handle the element `id` keeps between frames, and the text
/// it gives the copy.
fn retained(
    id: &GlobalElementId,
    text: &SharedString,
    window: &mut Window,
    cx: &mut App,
) -> (TextSelectionHandle, Rc<RefCell<Option<String>>>) {
    window.with_element_state(id, |retained: Option<Retained>, window| {
        let retained = retained.unwrap_or_else(|| {
            let handle = TextSelectionHandle::new(text.clone(), cx);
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
    })
}

/// A text of more visual lines than this is in the selection's hit test only
/// where it shows, until something in it is selected.
const MANY_LINES: usize = 100;

/// `text` at Chromium's tab stops and line breaks, selectable in the window's
/// selection (`order` its place in reading order). The parent's text style
/// draws it: `whitespace_nowrap` keeps each line whole (`pre`), as the diff's
/// cell does; `whitespace_normal` wraps (`pre-wrap`), with [`Self::break_words`]
/// for `overflow-wrap: break-word` (`break-words`), as the Git console does.
pub struct SelectableTabText {
    id: ElementId,
    text: SharedString,
    /// Its place in reading order; `None`: where it is painted.
    order: Option<u64>,
    tab: Option<TabText>,
    console: bool,
    layout: TabTextLayout,
}

impl SelectableTabText {
    /// The text `text`, its element id `id` (stable across frames: it keeps
    /// the selection).
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        Self::from_tab_text(id, text.clone(), tab_text(text))
    }

    /// [`Self::new`] for a [`TabText`] of `text` already set up (highlights,
    /// its layout's handle).
    pub fn from_tab_text(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        tab: TabText,
    ) -> Self {
        let text = text.into();
        let layout = tab.layout().clone();
        Self {
            id: id.into(),
            text,
            order: None,
            tab: Some(tab),
            console: false,
            layout,
        }
    }

    /// Places the text in the window selection's reading order.
    pub fn document_order(mut self, order: u64) -> Self {
        self.order = Some(order);
        self
    }

    /// Sets `overflow-wrap: break-word` (Tailwind's `break-words`) on the
    /// underlying [`TabText`].
    pub fn break_words(mut self) -> Self {
        self.console = true;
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

/// What the element keeps between frames: its participant in the window's
/// selection, and the text it last gave the copy.
struct Retained {
    handle: TextSelectionHandle,
    copied: Rc<RefCell<Option<String>>>,
    // A drag changes the selection without a frame of its own.
    _refresh: Subscription,
}

/// A visual line as the selection sees it: laid out, never painted.
struct Row {
    /// Which visual line.
    line: usize,
    /// Its first byte in the source text.
    start: usize,
    text: SharedString,
    layout: TextLayout,
}

#[doc(hidden)]
pub struct Laid {
    handle: TextSelectionHandle,
    copied: Rc<RefCell<Option<String>>>,
    drawn: AnyElement,
    layout: TabTextLayout,
    rows: Vec<Row>,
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
        let (handle, copied) = retained(
            global_id.expect("SelectableTabText has an id"),
            &self.text,
            window,
            cx,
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
                rows: Vec::new(),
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
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&laid.handle, window, cx);
        let registration = match self.order {
            Some(order) => registration.with_document_order(order),
            None => registration.in_paint_order(),
        };
        laid.handle.register(registration, window, cx);

        let origin = laid.layout.origin().unwrap_or(bounds.origin);
        let lines = laid.layout.lines().unwrap_or_default();
        let whole = lines.len() <= MANY_LINES
            || laid.handle.snapshot(cx).is_some()
            || laid.handle.has_local_selection(cx);
        let shown = window.content_mask().bounds;
        laid.rows.clear();
        let max_space = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        // Each visual line, laid out and prepainted where `TabText` drew it
        // (never painted): out of the flow, so it sizes nothing, and
        // `whitespace_nowrap` so GPUI never wraps it.
        for (row, line_range) in lines.iter().enumerate() {
            let y = origin.y + laid.line_height * row;
            if !whole && (y + laid.line_height < shown.top() || y > shown.bottom()) {
                continue;
            }
            let text = SharedString::from(self.text[line_range.clone()].to_owned());
            let styled = StyledText::new(text.clone());
            let layout = styled.layout().clone();
            let x = laid.layout.x_for(row, 0).unwrap_or(0.);
            let mut element = div().whitespace_nowrap().child(styled).into_any_element();
            element.prepaint_as_root(point(origin.x + px(x), y), max_space, window, cx);
            laid.rows.push(Row {
                line: row,
                start: line_range.start,
                text,
                layout,
            });
        }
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
        let caret = |row: usize, index: usize| {
            Bounds::new(
                point(origin.x + x(row, index), origin.y + laid.line_height * row),
                size(px(0.), laid.line_height),
            )
        };
        // Each visual line's hard line, as the visual lines it spans: one
        // starts where the byte before a visual line is its `\n`.
        let lines = laid.layout.lines().unwrap_or_default();
        let order = self.order.unwrap_or(0);
        let mut hard: Vec<Range<usize>> = Vec::new();
        for (row, r) in lines.iter().enumerate() {
            match hard.last_mut() {
                Some(line) if !self.text[..r.start].ends_with('\n') => line.end = row + 1,
                _ => hard.push(row..row + 1),
            }
        }
        // Each visual line's run covers it to the box's right edge (or the
        // line's, if wider): a click past a short line's end still finds it.
        // Three clicks on any of a hard line's visual lines select the whole
        // hard line, as Chromium selects a paragraph (U36c2y1).
        let mut hard = hard.iter().peekable();
        let runs: Vec<TextSelectionRun> = laid
            .rows
            .iter()
            .map(|r| {
                while hard.next_if(|line| line.end <= r.line).is_some() {}
                let line = hard.peek().expect("every line is in a hard one");
                let first = line.start;
                let last = line.end - 1;
                let end = lines[last].len();
                // In the console, Chromium's paragraph runs on to the next
                // one's start (U36c2y3): the row after the line's `\n`, or,
                // after the output's last line, the next entry or the
                // prompt, which always follow; the selection ends at the
                // start of the row under the text, and the copy takes in the
                // line break (below).
                let edges = if self.console {
                    Some((caret(first, 0), caret(line.end, 0)))
                } else {
                    (lines[first].start < lines[last].end)
                        .then(|| (caret(first, 0), caret(last, end)))
                };
                let row = r.line;
                let top = origin.y + laid.line_height * row;
                let left = origin.x + x(row, 0);
                let right = (origin.x + x(row, r.text.len())).max(bounds.right());
                let span = Bounds::from_corners(
                    point(left, top),
                    point(right.max(left), top + laid.line_height),
                );
                let run = TextSelectionRun::new(r.text.clone(), r.layout.clone(), span)
                    .with_document_order(order);
                // A visual line that goes on from the one before it, a soft
                // wrap apart: a double click takes in a word the wrap broke
                // (`break-words`) from either part, as Chromium's word does
                // (U36c2y3a; the kit's word was the run's own part of it).
                let prev = row.checked_sub(1).map(|p| &lines[p]);
                let run = match prev {
                    Some(p) if p.end == r.start && !self.text[..r.start].ends_with('\n') => {
                        run.with_soft_wrap_before()
                    }
                    _ => run,
                };
                match edges {
                    Some((start, end)) => run.with_triple_click_edges(start, end),
                    // An empty line: as the kit's, nothing to select.
                    None => run,
                }
            })
            .collect();
        let projection = laid.handle.update_runs(&runs, cx);
        // The selected bytes of the source text: spanning from the earliest
        // selected line byte to the latest keeps hard `\n`s between lines and
        // adds none at soft wraps.
        let mut selected = laid
            .rows
            .iter()
            .zip(projection.ranges())
            .filter_map(|(row, r)| {
                let r = r.as_ref().filter(|r| !r.is_empty())?;
                Some(row.start + r.start..row.start + r.end)
            })
            .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end));
        // A caret at column zero projects no glyphs on that row.
        // Include the intervening LF only when the selection crosses
        // into the next row, never for a drag past the right edge.
        let snapshot = laid.handle.snapshot(cx);
        let mut trailing_break = false;
        if self.console
            && let Some(points) = snapshot.and_then(|s| s.window_points())
        {
            let a = points.anchor().y;
            let b = points.cursor().y;
            for (row, next) in lines.iter().enumerate().skip(1) {
                let top = origin.y + laid.line_height * row;
                if a.min(b) < top && top <= a.max(b) && self.text[..next.start].ends_with('\n') {
                    let span = selected.get_or_insert(next.start - 1..next.start);
                    span.start = span.start.min(next.start - 1);
                    span.end = span.end.max(next.start);
                }
            }
            // The output's last line break (U36c2y3): the text has none (the
            // console trims it), but a selection that ends where a triple
            // click on the last line ends, at the start of the row under the
            // text, copies one, as Chromium's runs on to the next block. A
            // selection reaching further takes in the next entry's text,
            // which the kit's copy puts a line apart already.
            let below = caret(lines.len(), 0).origin;
            let (lower, upper) = if (b, points.cursor().x) > (a, points.anchor().x) {
                (points.cursor(), points.anchor())
            } else {
                (points.anchor(), points.cursor())
            };
            let near = |p: Pixels, q: Pixels| (p - q).abs() < px(0.5);
            trailing_break = selected.is_some()
                && upper.y < below.y
                && near(lower.y, below.y)
                && near(lower.x, below.x);
        }
        // As the kit's `SelectableText`: a frame more when what the text
        // gives the copy changes.
        let participates = snapshot.is_some() || laid.handle.has_local_selection(cx);
        let copy = participates.then(|| {
            let mut copy = selected
                .clone()
                .map_or_else(String::new, |r| self.text[r].to_owned());
            if trailing_break {
                copy.push('\n');
            }
            copy
        });
        if *laid.copied.borrow() != copy {
            *laid.copied.borrow_mut() = copy;
            window.refresh();
        }
        if let Some(range) = selected {
            let color = gpui_kit::base::Theme::global(cx).tokens.colors.selection;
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
    use super::cut_range;

    #[test]
    fn a_cut_line_copies_its_rest_from_the_ellipsis_on() {
        let (text, shown) = ("/home/\u{e9}t\u{e9}/project", "/home/\u{e9}\u{2026}");
        assert_eq!(&text[cut_range(text, shown, 0..shown.len())], text);
        assert_eq!(&text[cut_range(text, shown, 1..5)], "home");
        assert_eq!(
            &text[cut_range(text, shown, 8..shown.len())],
            "t\u{e9}/project"
        );
        assert_eq!(&text[cut_range(text, text, 0..5)], "/home");
    }
}
