//! [`pre_lines`]: a long read-only `white-space: pre` text, of which only the
//! lines that show are laid out (GF272: a session's Raw view, a line per
//! message).
//!
//! It is as wide as its longest line and as tall as all of them, so the box
//! around it scrolls both ways as over the whole text. To the window's text
//! selection it is one text: the lines the two ends of the selection are on
//! are laid out too, wherever they are, and what is between them is copied
//! from the source. A screen reader gets the whole text.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, Font, GlobalElementId,
    HitboxBehavior, InspectorElementId, IntoElement, LayoutId, LineLayout, ParentElement as _,
    Pixels, Point, SharedString, Style, Styled as _, StyledText, Subscription, TextLayout, Window,
    div, fill, point, px, size,
};

thread_local! {
    static LINES_LAID: Cell<usize> = const { Cell::new(0) };
    static LINES_MEASURED: Cell<usize> = const { Cell::new(0) };
}

/// How many lines this thread laid out to draw (tests).
#[doc(hidden)]
pub fn lines_laid() -> usize {
    LINES_LAID.with(Cell::get)
}

/// How many lines this thread laid out to find a text's widest (tests).
#[doc(hidden)]
pub fn lines_measured() -> usize {
    LINES_MEASURED.with(Cell::get)
}

/// `text` in the parent's text style, which is of a fixed-width font. `id` is
/// its own among its siblings (it keeps the selection between frames).
pub fn pre_lines(id: impl Into<ElementId>, text: impl Into<SharedString>) -> PreLines {
    PreLines {
        id: id.into(),
        text: text.into(),
    }
}

/// See [`pre_lines`].
pub struct PreLines {
    id: ElementId,
    text: SharedString,
}

/// Where the lines of a text are, and how wide the widest is.
struct Lines {
    text: SharedString,
    font: (Font, Pixels),
    /// Each line's first byte.
    starts: Vec<usize>,
    width: Cell<Pixels>,
}

impl Lines {
    fn new(text: SharedString, font: (Font, Pixels), window: &Window) -> Self {
        let breaks = text.bytes().enumerate().filter(|(_, b)| *b == b'\n');
        let starts = std::iter::once(0)
            .chain(breaks.map(|(i, _)| i + 1))
            .collect();
        let lines = Self {
            text,
            font,
            starts,
            width: Cell::default(),
        };
        lines.width.set(lines.widest(window).ceil());
        lines
    }

    fn range(&self, line: usize) -> Range<usize> {
        let next = self.starts.get(line + 1);
        self.starts[line]..next.map_or(self.text.len(), |next| next - 1)
    }

    /// The widest line. Every printable ASCII character is as wide as a `0`;
    /// a line with others is laid out if it can be the widest.
    fn widest(&self, window: &Window) -> Pixels {
        let (font, font_size) = &self.font;
        let style = window.text_style();
        let laid = |text: &str| {
            LINES_MEASURED.with(|n| n.set(n.get() + 1));
            let run = style.to_run(text.len());
            let system = window.text_system();
            system.layout_line(text, *font_size, &[run], None).width
        };
        debug_assert_eq!(&style.font(), font);
        const PROBE: &str = "0000000000000000000000000000000000000000000000000000000000000000";
        let advance = laid(PROBE) / PROBE.len() as f32;
        let mut widest = px(0.);
        let mut others = Vec::new();
        for line in 0..self.starts.len() {
            let text = &self.text[self.range(line)];
            let ascii = text.bytes().filter(|b| (0x20..0x7f).contains(b)).count();
            let plain = advance * ascii as f32;
            if ascii == text.len() {
                widest = widest.max(plain);
            } else {
                // No other character is wider than two ems, but for a few
                // ligatures: `prepaint` widens the box when one shows.
                let other = text.chars().count() - ascii;
                others.push((plain + *font_size * 2. * other as f32, text));
            }
        }
        others.sort_by(|(a, _), (b, _)| b.as_f32().total_cmp(&a.as_f32()));
        for (at_most, text) in others {
            if at_most <= widest {
                break;
            }
            widest = widest.max(laid(text));
        }
        widest
    }
}

/// What the element keeps between frames.
struct Retained {
    handle: TextSelectionHandle,
    lines: Rc<RefCell<Arc<Lines>>>,
    /// The selected bytes as last painted; `None`: no part in the selection.
    copied: Rc<RefCell<Option<Range<usize>>>>,
    // A drag changes the selection without a frame of its own.
    _refresh: Subscription,
}

/// A line that is laid out.
struct Row {
    line: usize,
    text: SharedString,
    layout: TextLayout,
    element: AnyElement,
}

#[doc(hidden)]
pub struct Laid {
    handle: TextSelectionHandle,
    lines: Arc<Lines>,
    copied: Rc<RefCell<Option<Range<usize>>>>,
    line_height: Pixels,
}

#[doc(hidden)]
#[derive(Default)]
pub struct Shown {
    rows: Vec<Row>,
    /// The selection's upper and lower end, and the lines they are on.
    ends: Option<[(Point<Pixels>, usize); 2]>,
}

impl Shown {
    fn row(&self, line: usize) -> Option<&Row> {
        self.rows.iter().find(|r| r.line == line)
    }

    /// The selected bytes of the source.
    fn selected(&self, lines: &Lines, bounds: Bounds<Pixels>) -> Option<Range<usize>> {
        let [(upper, first), (lower, last)] = self.ends?;
        let at = |line: usize, x: Pixels| {
            let layout = self.row(line)?.layout.line_layouts().first()?.clone();
            let index = index_at(&layout.unwrapped_layout, x - bounds.left());
            Some(lines.starts[line] + index)
        };
        // An end above the text or below it takes in all there is that way.
        let start = if upper.y < bounds.top() {
            0
        } else {
            at(first, upper.x)?
        };
        let end = if lower.y >= bounds.bottom() {
            lines.text.len()
        } else {
            at(last, lower.x)?
        };
        // Right to left on one line, the left end comes later.
        let (start, end) = (start.min(end), start.max(end));
        (start < end).then_some(start..end)
    }
}

/// The first character whose middle is at `x` or past it, as the kit's
/// selection takes one in from its middle on.
fn index_at(layout: &LineLayout, x: Pixels) -> usize {
    let mut glyphs = layout.runs.iter().flat_map(|r| &r.glyphs).peekable();
    while let Some(glyph) = glyphs.next() {
        let right = glyphs.peek().map_or(layout.width, |next| next.position.x);
        if (glyph.position.x + right) / 2. >= x {
            return glyph.index;
        }
    }
    layout.len
}

impl IntoElement for PreLines {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for PreLines {
    type RequestLayoutState = Laid;
    type PrepaintState = Shown;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Laid) {
        window.record_laid_out_text(&self.text);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.pixel_snap(
            style
                .line_height
                .to_pixels(font_size.into(), window.rem_size()),
        );
        let font = (style.font(), font_size);
        let text = &self.text;
        let laid = window.with_element_state(
            id.expect("PreLines has an id"),
            |retained: Option<Retained>, window| {
                let retained = retained.unwrap_or_else(|| {
                    let lines = Lines::new(text.clone(), font.clone(), window);
                    let lines = Rc::new(RefCell::new(Arc::new(lines)));
                    let copied: Rc<RefCell<Option<Range<usize>>>> = Rc::default();
                    // No text of its own to copy: it would hold a second one.
                    let handle = TextSelectionHandle::new("", cx);
                    handle.copy_with(
                        {
                            let (lines, copied) = (lines.clone(), copied.clone());
                            move |_| {
                                let range = copied.borrow().clone().unwrap_or_default();
                                let text = lines.borrow().text.clone();
                                text.get(range).unwrap_or_default().to_owned()
                            }
                        },
                        cx,
                    );
                    let refresh = handle.refresh_window_on_change(window, cx);
                    Retained {
                        handle,
                        lines,
                        copied,
                        _refresh: refresh,
                    }
                });
                // The held text is alive, so another one isn't where it is.
                let held = retained.lines.borrow().clone();
                let same = held.text.as_ptr() == text.as_ptr() && held.text.len() == text.len();
                if !same || held.font != font {
                    let lines = Lines::new(text.clone(), font, window);
                    *retained.lines.borrow_mut() = Arc::new(lines);
                }
                let laid = Laid {
                    handle: retained.handle.clone(),
                    lines: retained.lines.borrow().clone(),
                    copied: retained.copied.clone(),
                    line_height,
                };
                (laid, retained)
            },
        );
        let mut style = Style::default();
        style.size.width = laid.lines.width.get().into();
        style.size.height = (line_height * laid.lines.starts.len() as f32).into();
        style.flex_shrink = 0.;
        (window.request_layout(style, [], cx), laid)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) -> Shown {
        window.place_a11y_text(&self.text, bounds);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox, bounds)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&laid.handle, window, cx)
            .in_paint_order();
        laid.handle.register(registration, window, cx);

        let lines = &laid.lines;
        let count = lines.starts.len();
        // A hair's breadth down, for what rounding takes off a line's top.
        let line_at = |y: Pixels| {
            let line = (y - bounds.top()) / laid.line_height + 0.001;
            (line.max(0.) as usize).min(count - 1)
        };
        let ends = laid.handle.snapshot(cx).and_then(|s| s.window_points());
        let ends = ends.map(|p| {
            let (a, b) = (p.anchor(), p.cursor());
            let on = |p: Point<Pixels>| (p, line_at(p.y));
            let (a, b) = (on(a), on(b));
            // On one line, the one to the left comes first.
            if (a.1, a.0.x) <= (b.1, b.0.x) {
                [a, b]
            } else {
                [b, a]
            }
        });
        let mask = window.content_mask().bounds.intersect(&bounds);
        let mut wanted: Vec<usize> = if mask.is_empty() {
            Vec::new()
        } else {
            (line_at(mask.top())..=line_at(mask.bottom())).collect()
        };
        wanted.extend(ends.iter().flatten().map(|(_, line)| *line));
        wanted.sort_unstable();
        wanted.dedup();
        LINES_LAID.with(|n| n.set(n.get() + wanted.len()));

        let space = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        let rows = wanted.into_iter().map(|line| {
            let text = SharedString::from(lines.text[lines.range(line)].to_owned());
            let styled = StyledText::new(text.clone());
            let layout = styled.layout().clone();
            let mut element = div().whitespace_nowrap().child(styled).into_any_element();
            let origin = point(bounds.left(), bounds.top() + laid.line_height * line as f32);
            // The whole text is the screen reader's, not its lines.
            window.with_a11y_texts(false, |window| {
                element.prepaint_as_root(origin, space, window, cx)
            });
            Row {
                line,
                text,
                layout,
                element,
            }
        });
        let rows: Vec<Row> = rows.collect();
        let drawn = rows.iter().map(|r| r.layout.bounds().size.width);
        let widest = drawn.fold(px(0.), Pixels::max).ceil();
        if widest > lines.width.get() {
            lines.width.set(widest);
            window.refresh();
        }
        Shown { rows, ends }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        shown: &mut Shown,
        window: &mut Window,
        cx: &mut App,
    ) {
        let lines = &laid.lines;
        // For the word or the line under a click, which is on a line that
        // shows. What is selected is worked out here: the kit would look at
        // each character of an end's line, which can be a whole file.
        let top = |line: usize| bounds.top() + laid.line_height * line as f32;
        let runs: Vec<TextSelectionRun> = (shown.rows.iter())
            .map(|r| {
                let span = Bounds::new(
                    point(bounds.left(), top(r.line)),
                    size(bounds.size.width, laid.line_height),
                );
                TextSelectionRun::new(r.text.clone(), r.layout.clone(), span)
            })
            .collect();
        laid.handle.set_hit_test_runs(&runs, cx);

        let selected = shown.selected(lines, bounds);
        let participates = shown.ends.is_some() || laid.handle.has_local_selection(cx);
        let copied = participates.then(|| selected.clone().unwrap_or_default());
        // As the kit's `SelectableText`: a frame more when what the text
        // gives the copy changes.
        if *laid.copied.borrow() != copied {
            *laid.copied.borrow_mut() = copied;
            window.refresh();
        }
        if let Some(selected) = selected {
            let color = gpui_kit::base::Theme::global(cx).tokens.colors.selection;
            for row in &shown.rows {
                let line = lines.range(row.line);
                let from = selected.start.max(line.start);
                let to = selected.end.min(line.end);
                let layouts = row.layout.line_layouts();
                let Some(layout) = layouts.first().filter(|_| from < to) else {
                    continue;
                };
                let x = |at: usize| {
                    let x = layout.unwrapped_layout.x_for_index(at - line.start);
                    bounds.left() + x
                };
                let y = top(row.line);
                let lit =
                    Bounds::from_corners(point(x(from), y), point(x(to), y + laid.line_height));
                window.paint_quad(fill(lit, color));
            }
        }
        for row in &mut shown.rows {
            row.element.paint(window, cx);
        }
    }
}
