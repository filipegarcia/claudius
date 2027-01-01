//! Brings the find bar's current match into view (`scrollRangeIntoView` in
//! `lib/client/find-in-transcript.ts`). The painter of the match reports
//! where it stands, so the text scrolled to is the text marked.

use claudius_gpui_theme::reveal::{self, Hit};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ListOffset, Pixels, Styled as _, StyledText, Window, canvas, point, px,
    size,
};

use super::TranscriptView;
use crate::rows::Row;

/// A match to bring into view. Rows measure as they come into view, so it
/// takes a few frames.
pub(super) struct PendingFind {
    /// Frames left to wait or scroll in, so a match that never draws
    /// doesn't move the list later.
    frames: u8,
    last_top: Option<ListOffset>,
}

impl PendingFind {
    pub(super) fn new() -> Self {
        Self {
            frames: 12,
            last_top: None,
        }
    }
}

/// How far to scroll the list for a match (`top`, `height`) in a view
/// (`view`, `view_h`): none inside the band from 25% to 85%, else to its
/// centre.
fn band_delta(top: f32, height: f32, view: f32, view_h: f32) -> Option<f32> {
    let inside = top >= view + view_h * 0.25 && top + height <= view + view_h * 0.85;
    (!inside).then_some(top - view - view_h / 2. + height / 2.)
}

impl TranscriptView {
    /// The frame's elements around the rows while a match is awaited: one
    /// before them and one after them and the stuck prompt.
    pub(super) fn find_probes(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, AnyElement)> {
        let pending = self.pending_find.as_mut()?;
        if pending.frames == 0 {
            self.pending_find = None;
            return None;
        }
        pending.frames -= 1;
        let view = cx.entity().downgrade();
        let done = canvas(
            move |_, _, cx| {
                let hit = reveal::take();
                cx.defer(move |cx| {
                    let _ = view.update(cx, |this, cx| match hit {
                        Some(hit) => this.find_hit(hit, cx),
                        // Nothing drawn yet: the wait runs out by itself.
                        None => cx.notify(),
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        Some((reveal::opens().into_any_element(), done.into_any_element()))
    }

    fn find_hit(&mut self, hit: Hit, cx: &mut Context<Self>) {
        self.found = Some(hit);
        let view = self.list.viewport_bounds();
        let (b, top) = (hit.bounds, self.list.logical_scroll_top());
        let Some(pending) = self.pending_find.as_mut() else {
            return;
        };
        // The stuck prompt stays put while the list scrolls.
        let in_view = b.top() >= view.top() && b.bottom() <= view.bottom();
        let delta = band_delta(
            b.top().into(),
            b.size.height.into(),
            view.top().into(),
            view.size.height.into(),
        );
        let stands = delta.is_none() || pending.last_top == Some(top);
        let sticky = self.find_highlight.as_ref().is_some_and(|f| {
            let uuid = f.spec.current_uuid.as_deref();
            self.pin.is_some_and(|g| {
                self.transcript.rows[g.row..g.pills_end]
                    .iter()
                    .any(|r| match r {
                        Row::User(u) => Some(&*u.uuid) == uuid,
                        Row::System(s) => Some(&*s.uuid) == uuid,
                        _ => false,
                    })
            })
        });
        if stands || (sticky && in_view) {
            if !hit.moved {
                self.pending_find = None;
                return;
            }
        } else if let Some(delta) = delta {
            pending.last_top = Some(top);
            self.list.pause_following_tail();
            self.list.scroll_by(px(delta));
        }
        cx.notify();
    }

    /// Where the last match brought into view stood.
    pub fn found(&self) -> Option<Hit> {
        self.found
    }
}

/// How the match in `child` is found once it is laid out.
pub(super) enum At {
    /// The text view asks to scroll to it (`TextViewState::reveal_range`).
    Asked,
    /// The bytes `start..end` of a text, by its layout.
    Text(gpui_kit::TextLayout, usize, usize),
}

/// `child`, which holds the current match.
pub(super) struct Found {
    child: AnyElement,
    at: At,
}

impl Found {
    pub(super) fn markdown(child: AnyElement) -> AnyElement {
        Self {
            child,
            at: At::Asked,
        }
        .into_any_element()
    }

    /// `text` with the current one of `ranges` reported.
    pub(super) fn text(text: StyledText, ranges: &[(std::ops::Range<usize>, bool)]) -> AnyElement {
        let Some((r, _)) = ranges.iter().find(|(_, current)| *current) else {
            return text.into_any_element();
        };
        let at = At::Text(text.layout().clone(), r.start, r.end);
        Self {
            child: text.into_any_element(),
            at,
        }
        .into_any_element()
    }
}

impl IntoElement for Found {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Found {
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
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
        if !reveal::wanted() {
            return;
        }
        let bounds = match &self.at {
            // Taken, so the list doesn't scroll it to its edge by itself.
            At::Asked => window.take_autoscroll(),
            At::Text(layout, start, end) => layout.position_for_index(*start).map(|from| {
                let to = layout
                    .position_for_index(*end)
                    .filter(|to| to.y == from.y && to.x > from.x)
                    .unwrap_or(from + point(px(1.), px(0.)));
                Bounds::new(from, size(to.x - from.x, layout.line_height()))
            }),
        };
        if let Some(bounds) = bounds {
            reveal::report(bounds, window);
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

#[cfg(test)]
mod tests {
    use super::band_delta;

    #[test]
    fn a_match_moves_to_the_centre_only_from_outside_the_middle_band() {
        assert_eq!(band_delta(125., 20., 0., 500.), None);
        assert_eq!(band_delta(405., 20., 0., 500.), None);
        assert_eq!(band_delta(124., 20., 0., 500.), Some(-116.));
        assert_eq!(band_delta(406., 20., 0., 500.), Some(166.));
    }
}
