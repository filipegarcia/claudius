//! The session tabs' two pointer drags (U04c), from `SessionTabs.tsx`:
//! moving a tab to another slot (`startTabDrag`, :515–571) and resizing
//! every label from a tab's right-edge handle (`onResizeStart` / `Move` /
//! `End`, :445–468). Pure: the shell feeds it the presses, the pointer's
//! moves and the release, and runs what the release asks for
//! (`onReorder`, `onLabelWidthChange`).
//!
//! As in the React strip, a tab press becomes a drag only once the pointer
//! has moved 4 px; until then the release is a click. While it drags, the
//! other tabs slide by the dragged tab's width to open the slot it would
//! drop into ([`tab_shift_for_reorder`]), a clone follows the pointer, and
//! the click the release makes on the tab is swallowed. The reorder itself
//! happens on release only.

use crate::tabs::{TAB_LABEL_MAX, TAB_LABEL_MIN};

/// A point in window pixels, `(x, y)`.
pub type Pt = (f32, f32);

/// A drawn tab's box in window pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// How far (`Math.hypot`, px) the pointer moves before a press is a drag
/// (`startTabDrag`'s threshold, :534).
pub const DRAG_THRESHOLD_PX: f32 = 4.;

/// `tabShiftForReorder` (:96–106): how far a tab that isn't dragged
/// slides while one is, to show the slot the drag would land in.
pub fn tab_shift_for_reorder(idx: usize, from: usize, over: usize, dragged_width: f32) -> f32 {
    // (The dragged tab itself, `idx == from`, falls through to 0.)
    if from < idx && over >= idx {
        -dragged_width
    } else if from > idx && over <= idx {
        dragged_width
    } else {
        0.
    }
}

/// `computeReorderOverIdx` (:115–131): the splice index the dragged tab
/// would drop at, from every tab's `(left, width)` in strip order (`None`:
/// the dragged tab, a hidden one, one not drawn) and the pointer's x: the
/// first tab whose middle is right of the pointer, else the last slot.
pub fn compute_reorder_over_idx(rects: &[Option<(f32, f32)>], from: usize, x: f32) -> usize {
    for (i, r) in rects.iter().enumerate() {
        if i == from {
            continue;
        }
        let Some((left, width)) = r else {
            continue;
        };
        if x < left + width / 2. {
            return if from < i { i - 1 } else { i };
        }
    }
    rects.len().saturating_sub(1)
}

/// A tab drag past the threshold (`DragState`, :488–500).
#[derive(Clone, Debug, PartialEq)]
pub struct TabDrag {
    pub id: String,
    pub from: usize,
    /// Where it would drop (a splice index into the strip).
    pub over: usize,
    pub width: f32,
    pub height: f32,
    /// The pointer's offset in the tab when it was pressed.
    pub offset: Pt,
    /// The pointer now.
    pub pos: Pt,
    /// The strip is a column (tab placement left / right): the tabs slide
    /// along y, by the dragged tab's height.
    pub vertical: bool,
}

impl TabDrag {
    /// How far the strip's tab at `idx` slides now.
    pub fn shift(&self, idx: usize) -> f32 {
        let size = if self.vertical {
            self.height
        } else {
            self.width
        };
        tab_shift_for_reorder(idx, self.from, self.over, size)
    }

    /// The clone's top-left (`left: x - offsetX, top: y - offsetY`).
    pub fn clone_origin(&self) -> Pt {
        (self.pos.0 - self.offset.0, self.pos.1 - self.offset.1)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Press {
    Tab {
        id: String,
        from: usize,
        start: Pt,
        rect: Rect,
        drag: Option<TabDrag>,
    },
    Resize {
        start_x: f32,
        start_w: f32,
        /// `sign`: -1 for the right-docked column, whose handle is on its
        /// left edge (a drag left widens it).
        sign: f32,
        live: Option<f32>,
    },
}

/// What a release asks of the strip.
#[derive(Clone, Debug, PartialEq)]
pub enum Release {
    /// `onReorder(from, to)`: a drag that ended on another slot.
    Reorder { from: usize, to: usize },
    /// `onLabelWidthChange(width)`, already clamped to 60–600.
    LabelWidth(f32),
    /// A click, or a drag that ended where it started.
    Nothing,
}

/// The strip's pointer: at most one press (a tab's or the handle's), and
/// the tabs' boxes from the last frame.
#[derive(Clone, Debug, Default)]
pub struct StripPointer {
    press: Option<Press>,
    /// `dragSuppressClickRef`: a drag ended, so the click its release makes
    /// on the tab doesn't select it. Cleared by the next press.
    suppress_click: bool,
    rects: Vec<(String, Rect)>,
    /// The strip is a column: a drag follows y.
    vertical: bool,
}

impl StripPointer {
    /// Whether the strip is a column (tab placement left / right).
    pub fn set_vertical(&mut self, vertical: bool) {
        self.vertical = vertical;
    }

    /// The drawn tabs' boxes (the strip's prepaint).
    pub fn set_rects(&mut self, rects: Vec<(String, Rect)>) {
        self.rects = rects;
    }

    /// A drawn tab's box on the last frame.
    pub fn rect_of(&self, id: &str) -> Option<Rect> {
        self.rects.iter().find(|(t, _)| t == id).map(|(_, r)| *r)
    }

    /// The left button went down on the tab `id`, at `from` in the strip.
    pub fn press_tab(&mut self, id: &str, from: usize, pos: Pt) {
        let rect = self.rect_of(id).unwrap_or(Rect {
            left: pos.0,
            top: pos.1,
            ..Rect::default()
        });
        self.suppress_click = false;
        self.press = Some(Press::Tab {
            id: id.to_owned(),
            from,
            start: pos,
            rect,
            drag: None,
        });
    }

    /// The left button went down on a label handle, the labels `width` wide.
    pub fn press_resize(&mut self, x: f32, width: f32) {
        self.press_resize_signed(x, width, 1.);
    }

    /// [`Self::press_resize`] with the drag's direction (`sign`): -1 for
    /// the right-docked column's handle.
    pub fn press_resize_signed(&mut self, x: f32, width: f32, sign: f32) {
        self.press = Some(Press::Resize {
            start_x: x,
            start_w: width,
            sign,
            live: None,
        });
    }

    /// The pointer moved to `pos` over the strip `tabs`; whether what the
    /// strip draws changed.
    pub fn moved(&mut self, pos: Pt, tabs: &[String]) -> bool {
        // Axis-agnostic, as the TS feeds `{left: r.top, width: r.height}`
        // to the same helper for the column.
        let vertical = self.vertical;
        let rects: Vec<Option<(f32, f32)>> = tabs
            .iter()
            .map(|t| {
                self.rect_of(t).map(|r| {
                    if vertical {
                        (r.top, r.height)
                    } else {
                        (r.left, r.width)
                    }
                })
            })
            .collect();
        match &mut self.press {
            None => false,
            Some(Press::Resize {
                start_x,
                start_w,
                sign,
                live,
            }) => {
                let w = (*start_w + *sign * (pos.0 - *start_x))
                    .clamp(TAB_LABEL_MIN as f32, TAB_LABEL_MAX as f32);
                *live = Some(w);
                true
            }
            Some(Press::Tab {
                id,
                from,
                start,
                rect,
                drag,
            }) => {
                let (dx, dy) = (pos.0 - start.0, pos.1 - start.1);
                if drag.is_none() {
                    if dx.hypot(dy) < DRAG_THRESHOLD_PX {
                        return false;
                    }
                    self.suppress_click = true;
                }
                *drag = Some(TabDrag {
                    id: id.clone(),
                    from: *from,
                    over: compute_reorder_over_idx(
                        &rects,
                        *from,
                        if vertical { pos.1 } else { pos.0 },
                    ),
                    width: rect.width,
                    height: rect.height,
                    offset: (start.0 - rect.left, start.1 - rect.top),
                    pos,
                    vertical,
                });
                true
            }
        }
    }

    /// The button came up: the press ends, and what it asks for.
    pub fn release(&mut self) -> Release {
        match self.press.take() {
            Some(Press::Tab {
                from,
                drag: Some(d),
                ..
            }) if d.over != from => Release::Reorder { from, to: d.over },
            Some(Press::Resize { live: Some(w), .. }) => Release::LabelWidth(w),
            _ => Release::Nothing,
        }
    }

    /// Whether a press is in flight.
    pub fn pressed(&self) -> bool {
        self.press.is_some()
    }

    /// The tab drag in flight, once past the threshold.
    pub fn drag(&self) -> Option<&TabDrag> {
        match &self.press {
            Some(Press::Tab { drag, .. }) => drag.as_ref(),
            _ => None,
        }
    }

    /// The labels' width while the handle drags (`liveWidth`).
    pub fn live_width(&self) -> Option<f32> {
        match &self.press {
            Some(Press::Resize { live, .. }) => *live,
            _ => None,
        }
    }

    /// Whether a tab click now is a drag's release, not a select.
    pub fn click_suppressed(&self) -> bool {
        self.suppress_click
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("t{i}")).collect()
    }

    /// Five 100 px tabs from x = 0.
    fn five() -> StripPointer {
        let mut p = StripPointer::default();
        p.set_rects(
            (0..5)
                .map(|i| {
                    (
                        format!("t{i}"),
                        Rect {
                            left: i as f32 * 100.,
                            top: 0.,
                            width: 100.,
                            height: 36.,
                        },
                    )
                })
                .collect(),
        );
        p
    }

    #[test]
    fn shifts_open_the_slot() {
        // Dragging 1 over 3: 2 and 3 slide left; 0 and 4 stay.
        let s: Vec<f32> = (0..5)
            .map(|i| tab_shift_for_reorder(i, 1, 3, 80.))
            .collect();
        assert_eq!(s, [0., 0., -80., -80., 0.]);
        // Dragging 3 over 1: 1 and 2 slide right.
        let s: Vec<f32> = (0..5)
            .map(|i| tab_shift_for_reorder(i, 3, 1, 80.))
            .collect();
        assert_eq!(s, [0., 80., 80., 0., 0.]);
        // Over its own slot: nothing moves.
        assert!((0..5).all(|i| tab_shift_for_reorder(i, 2, 2, 80.) == 0.));
    }

    #[test]
    fn over_index_is_the_splice_target() {
        let r: Vec<Option<(f32, f32)>> = (0..5).map(|i| Some((i as f32 * 100., 100.))).collect();
        let mut without = r.clone();
        without[1] = None;
        // Left of tab 0's middle: slot 0.
        assert_eq!(compute_reorder_over_idx(&without, 1, 10.), 0);
        // Past 2's middle, before 3's: after removal, slot 2.
        assert_eq!(compute_reorder_over_idx(&without, 1, 260.), 2);
        // Past everything: the last slot.
        assert_eq!(compute_reorder_over_idx(&without, 1, 999.), 4);
        // A hidden tab doesn't count.
        let mut hidden = without.clone();
        hidden[2] = None;
        assert_eq!(compute_reorder_over_idx(&hidden, 1, 260.), 2);
        assert_eq!(compute_reorder_over_idx(&hidden, 1, 240.), 2);
        // Dragging right to left: no removal offset.
        let mut from3 = r.clone();
        from3[3] = None;
        assert_eq!(compute_reorder_over_idx(&from3, 3, 120.), 1);
        assert_eq!(compute_reorder_over_idx(&[], 0, 0.), 0);
    }

    #[test]
    fn a_press_drags_past_four_px_and_reorders_on_release() {
        let mut p = five();
        let tabs = ids(5);
        p.press_tab("t1", 1, (150., 18.));
        assert!(p.pressed());
        // 3 px, then 3.6 px on a diagonal (`Math.hypot`): still a click.
        assert!(!p.moved((153., 18.), &tabs));
        assert!(!p.moved((153., 20.), &tabs));
        assert!(p.drag().is_none());
        assert!(!p.click_suppressed());
        // Past the threshold: a drag, over its own slot.
        assert!(p.moved((150., 22.), &tabs));
        let d = p.drag().unwrap().clone();
        assert_eq!((d.from, d.over, d.width, d.height), (1, 1, 100., 36.));
        assert_eq!(d.offset, (50., 18.));
        assert!(p.click_suppressed());
        // Over tab 3's right half: slot 3; the clone follows the pointer.
        assert!(p.moved((370., 30.), &tabs));
        let d = p.drag().unwrap();
        assert_eq!(d.over, 3);
        assert_eq!(d.clone_origin(), (320., 12.));
        assert_eq!(
            (0..5).map(|i| d.shift(i)).collect::<Vec<_>>(),
            [0., 0., -100., -100., 0.]
        );
        assert_eq!(p.release(), Release::Reorder { from: 1, to: 3 });
        assert!(!p.pressed() && p.drag().is_none());
        // The release's click is swallowed until the next press.
        assert!(p.click_suppressed());
        p.press_tab("t0", 0, (10., 10.));
        assert!(!p.click_suppressed());
        assert_eq!(p.release(), Release::Nothing);
        // 3 px across and 3 down is 4.2 px: a drag, though neither axis
        // reached 4.
        p.press_tab("t2", 2, (250., 10.));
        assert!(p.moved((253., 13.), &tabs));
        assert!(p.drag().is_some());
        assert_eq!(p.release(), Release::Nothing);
    }

    #[test]
    fn a_drag_back_home_or_a_click_asks_nothing() {
        let mut p = five();
        let tabs = ids(5);
        p.press_tab("t2", 2, (250., 10.));
        assert!(p.moved((390., 10.), &tabs));
        assert!(p.moved((255., 10.), &tabs));
        assert_eq!(p.drag().unwrap().over, 2);
        assert_eq!(p.release(), Release::Nothing);
        // No press: a move draws nothing new; a release asks nothing.
        assert!(!p.moved((10., 10.), &tabs));
        assert_eq!(p.release(), Release::Nothing);
        // A press with no box yet (not drawn) still drags, 0 wide.
        p.press_tab("t9", 4, (10., 10.));
        assert!(p.moved((30., 10.), &tabs));
        assert_eq!(p.drag().unwrap().width, 0.);
    }

    #[test]
    fn the_handle_resizes_clamped_and_commits_on_release() {
        let mut p = StripPointer::default();
        p.press_resize(400., 180.);
        assert_eq!(p.live_width(), None);
        assert!(p.moved((460., 0.), &[]));
        assert_eq!(p.live_width(), Some(240.));
        assert!(p.drag().is_none());
        // Clamped to 60–600 both ways.
        p.moved((-500., 0.), &[]);
        assert_eq!(p.live_width(), Some(60.));
        p.moved((2000., 0.), &[]);
        assert_eq!(p.live_width(), Some(600.));
        p.moved((410.5, 0.), &[]);
        assert_eq!(p.release(), Release::LabelWidth(190.5));
        assert_eq!(p.live_width(), None);
        // A press and release with no move: nothing to save.
        p.press_resize(400., 180.);
        assert_eq!(p.release(), Release::Nothing);
    }
}
