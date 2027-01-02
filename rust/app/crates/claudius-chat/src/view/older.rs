//! Paging older messages in as the reader scrolls up (GF138): the
//! `IntersectionObserver` on `MessageList.tsx`'s top row, and the scroll
//! position it restores when messages land above the first one.
//!
//! **Asking.** The TS observes the top row with a 200 px margin, and
//! observes it anew each time `loadingOlder` flips (`loadOlder` is a new
//! callback then), which reports a row that is still in view again. So it
//! isn't the scroll that asks but the state: while there is more above, no
//! page is in flight and the top row is within 200 px, the next page is
//! asked for. A page too short to push the row away is followed by
//! another, and so is a chat too short to fill the window. That is read
//! after each layout ([`TranscriptView::older_probe`]), when the rows over
//! the viewport are measured ([`super::OVERDRAW`] px of them, more than
//! the margin).
//!
//! One difference: after a request that failed on the way (offline, not an
//! error status, which ends the paging), the TS asks again at once and for
//! as long as the row is in view. Here the next scroll does.
//!
//! **The reader's place.** The list keeps its first visible row across a
//! splice, except when that row is itself replaced: at the very top it is
//! "Scroll up for older messages", and the list would show the new page's
//! start. So the row being read is noted before the splice and put back in
//! the next frame. A row that wasn't at the viewport's top was some px
//! below it, and the rows now over it have no height yet: that row asks
//! the list to scroll (`request_autoscroll`), which measures upwards and
//! lays the same frame out again.

use gpui_kit::{
    Bounds, Context, IntoElement, ListOffset, Pixels, Size, Styled as _, Task, canvas, point, px,
};

use super::{LIST_PAD, TranscriptView};
use crate::rows::Row;

/// The observer's `rootMargin`, over the top row's own height (`py-2`
/// around a 14 px line, [`super::centered_note`]) and the padding above it.
const ASK_WITHIN: f32 = 200. + LIST_PAD + 30.;

/// Whether the top row may ask for a page.
#[derive(Default)]
enum Ask {
    #[default]
    Ready,
    /// A page is on its way.
    Waiting,
    /// The last request failed, with this much scrolled away above: not
    /// again until the reader scrolls.
    Failed(Pixels),
}

/// The row being read when messages landed above it.
struct Place {
    /// Its [`Row::key`].
    key: String,
    at: At,
}

#[derive(Clone, Copy)]
enum At {
    /// The viewport's top cuts it, this far into the row.
    Into(Pixels),
    /// It is this far below the viewport's top.
    Below(Pixels),
}

#[derive(Default)]
pub(super) struct Older {
    ask: Ask,
    task: Option<Task<()>>,
    /// Put back when the list is next drawn.
    place: Option<Place>,
    /// This frame's row to put this far below the viewport's top.
    below: Option<(usize, Pixels)>,
    /// The session's first message when the rows were last built.
    head: Option<String>,
}

impl Older {
    /// The reader scrolled: a failed page may be asked for again.
    pub(super) fn scrolled(&mut self) {
        if matches!(self.ask, Ask::Failed(_)) {
            self.ask = Ask::Ready;
        }
    }

    /// Something else decides where the list goes: a jump, a new prompt.
    pub(super) fn release(&mut self) {
        self.place = None;
    }
}

fn is_message(r: &Row) -> bool {
    matches!(r, Row::User(_) | Row::Assistant(_))
}

impl TranscriptView {
    /// An empty element laid out after the list, which asks for the older
    /// page when the top row is near.
    pub(super) fn older_probe(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
        canvas(
            move |_, _, cx| {
                let _ = view.update(cx, |this, cx| this.ask_older_near_top(cx));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    fn ask_older_near_top(&mut self, cx: &mut Context<Self>) {
        // This frame moved the list after the view was built over it (the
        // stuck prompt reads the scroll position).
        if self.older.below.take().is_some() {
            let view = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            });
        }
        if !matches!(
            self.transcript.rows.first(),
            Some(Row::Older { loading: false })
        ) || self.list.viewport_bounds().size.height <= px(0.)
        {
            return;
        }
        let above = -self.list.scroll_px_offset_for_scrollbar().y;
        let ask = match self.older.ask {
            Ask::Ready => true,
            Ask::Waiting => false,
            // The scrollbar moves the list without a scroll event.
            Ask::Failed(at) => (at - above).abs() > px(1.),
        };
        if !ask || above > px(ASK_WITHIN) {
            return;
        }
        self.older.ask = Ask::Waiting;
        // Not while drawing: the source may answer at once.
        let view = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = view.update(cx, |this, cx| this.load_older(cx));
        });
    }

    fn load_older(&mut self, cx: &mut Context<Self>) {
        let head = self.head_uuid();
        let Some(settled) = self.source.load_older(&self.session_id) else {
            // Nothing to ask (a resting tab): the next frame looks again.
            self.older.ask = Ask::Ready;
            return;
        };
        self.older.task = Some(cx.spawn(async move |this, cx| {
            let _ = settled.await;
            let _ = this.update(cx, |this, cx| this.older_settled(head, cx));
        }));
    }

    fn older_settled(&mut self, head: Option<String>, cx: &mut Context<Self>) {
        // The page can settle before the change notification arrives.
        self.refresh(cx);
        // By the messages, not the rows: the level can hide a whole page.
        let failed = matches!(
            self.transcript.rows.first(),
            Some(Row::Older { loading: false })
        ) && self.head_uuid() == head;
        self.older.ask = if failed {
            Ask::Failed(-self.list.scroll_px_offset_for_scrollbar().y)
        } else {
            Ask::Ready
        };
        cx.notify();
    }

    /// The rows were built: what the next build's head is compared with.
    pub(super) fn note_head(&mut self) {
        self.older.head = self.head_uuid();
    }

    /// The session's first message.
    fn head_uuid(&self) -> Option<String> {
        let mut head = None;
        self.source.read(&self.session_id, &mut |state| {
            head = state.messages.first().map(|m| m.uuid.clone());
        });
        head
    }

    /// Before the list is spliced from `old` to the new rows: notes the row
    /// being read. The splice replaces one range of rows, and a top row in
    /// it would leave the list at the range's start (GF621). A list that
    /// follows its tail stays there (`isNearBottomRef`).
    pub(super) fn hold_reading_place(&mut self, old: &[Row]) {
        let head = self.head_uuid();
        if self.older.place.is_some()
            || self.list.is_following_tail()
            || self.list.item_count() != old.len() + self.tail_len()
        {
            return;
        }
        let new = &self.transcript.rows;
        let Some(first) = old.iter().position(is_message) else {
            return;
        };
        let top = self.list.logical_scroll_top();
        // By the messages, hidden ones too (`MessageList.tsx` compares
        // `messages[0]`): the first visible row can stay the first while
        // rows that aren't messages land above it (GF199).
        let landed_above = self.older.head.is_some() && head.is_some() && self.older.head != head;
        if !landed_above && top.item_ix == 0 && top.offset_in_item <= px(0.) {
            // At the very top, as `scrollTop` 0 is.
            return;
        }
        let found = (top.item_ix.max(first)..old.len()).find_map(|ix| {
            let key = old[ix].key();
            find_row(new, &key, ix + new.len().saturating_sub(old.len())).map(|_| (ix, key))
        });
        let Some((ix, key)) = found else {
            // Nothing below survives: the nearest row above does.
            let above = old[..top.item_ix.min(old.len())]
                .iter()
                .rev()
                .map(Row::key)
                .find(|key| find_row(new, key, 0).is_some());
            self.older.place = above.map(|key| Place {
                key,
                at: At::Into(px(0.)),
            });
            return;
        };
        let at = if ix == top.item_ix {
            At::Into(top.offset_in_item)
        } else {
            let y = self
                .list
                .bounds_for_item(ix)
                .map_or(px(0.), |b| b.top() - self.list.viewport_bounds().top());
            At::Below(y.max(px(0.)))
        };
        self.older.place = Some(Place { key, at });
    }

    /// Puts the row [`Self::hold_reading_place`] noted back where it was.
    /// As the list is next drawn, not as the rows change: a wheel event
    /// between the two counts from the last frame's rows, and would throw
    /// the reader into the new page.
    pub(super) fn keep_reading_place(&mut self) {
        self.older.below = None;
        let Some(place) = self.older.place.take() else {
            return;
        };
        let rows = &self.transcript.rows;
        let Some(ix) = find_row(rows, &place.key, 0) else {
            return;
        };
        let offset_in_item = match place.at {
            At::Into(offset) => offset,
            At::Below(y) if y <= px(0.) => px(0.),
            At::Below(y) => {
                self.older.below = Some((ix, y));
                // Its top at the viewport's, so the probe asks for more.
                px(LIST_PAD)
            }
        };
        self.list.scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item,
        });
    }

    /// The list's first visible row as it will be drawn.
    pub(super) fn top_row(&self) -> ListOffset {
        match self.older.below {
            // Nothing of the row is scrolled away.
            Some((item_ix, _)) => ListOffset {
                item_ix,
                offset_in_item: px(0.),
            },
            None => self.list.logical_scroll_top(),
        }
    }

    /// In row `ix`, an empty element that asks the list to scroll until
    /// the row is where it was.
    pub(super) fn reading_place_probe(&self, ix: usize) -> Option<impl IntoElement + use<>> {
        let (_, y) = self.older.below.filter(|(row, _)| *row == ix)?;
        Some(
            canvas(
                move |bounds: Bounds<Pixels>, window, _| {
                    window.request_autoscroll(Bounds {
                        origin: point(bounds.origin.x, bounds.origin.y - y),
                        size: Size::default(),
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_0(),
        )
    }
}

/// Row `key`'s index: `guess`, else the first one.
fn find_row(rows: &[Row], key: &str, guess: usize) -> Option<usize> {
    if rows.get(guess).is_some_and(|r| r.key() == key) {
        return Some(guess);
    }
    rows.iter().position(|r| r.key() == key)
}
