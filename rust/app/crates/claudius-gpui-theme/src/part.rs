//! A part of a view that is drawn from its last picture until the view says
//! that it changed (GF905).
//!
//! A caret that blinks in a page's text field draws the page again, its long
//! list with it. A [`Part`] holds that list: GPUI replays what it painted,
//! and only [`Part::changed`], the part's own hover and scroll, or a new
//! size builds it anew. **Every change of what it shows has to say so.**

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels, Render,
    StyleRefinement, Styled as _, WeakEntity, Window, canvas, div,
};

type Draw<V> = fn(&mut V, &mut Window, &mut Context<V>) -> AnyElement;

struct Inner<V> {
    of: WeakEntity<V>,
    draw: Draw<V>,
}

impl<V: 'static> Render for Inner<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draw = self.draw;
        self.of
            .update(cx, |v, cx| draw(v, window, cx))
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// See the [module docs](self). Kept by the view.
pub struct Part<V> {
    view: Entity<Inner<V>>,
    /// Its width and height as last laid out, until it changes.
    size: Rc<Cell<Option<(Pixels, Pixels)>>>,
}

impl<V: 'static> Part<V> {
    /// The part of the view of `cx` that `draw` makes.
    pub fn new(draw: Draw<V>, cx: &mut Context<V>) -> Self {
        let of = cx.weak_entity();
        Part {
            view: cx.new(|_| Inner { of, draw }),
            size: Rc::default(),
        }
    }

    /// The part shows something else now. The view notifies itself.
    pub fn changed(&self, cx: &mut Context<V>) {
        self.size.set(None);
        self.view.update(cx, |_, cx| cx.notify());
    }

    /// The part in a box whose size `style` gives.
    pub fn sized(&self, style: StyleRefinement) -> AnyElement {
        self.view.clone().cached(style).into_any_element()
    }

    /// The part as wide as the box around it and as high as it gets.
    /// A change builds it twice: to measure it, then for the picture that
    /// later draws replay.
    pub fn by_content(&self, cx: &mut Context<V>) -> AnyElement {
        let known = self.size.get();
        let (size, view) = (self.size.clone(), cx.entity_id());
        let measure = canvas(
            move |bounds, window, cx| {
                let now = (bounds.size.width, bounds.size.height);
                if known.is_none_or(|(width, _)| width != now.0) {
                    size.set(known.is_none().then_some(now));
                    if known.is_some() {
                        // Its texts wrap elsewhere: measured in another draw.
                        window.defer(cx, move |_, cx| cx.notify(view));
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let part = match known {
            Some((_, height)) => {
                self.sized(StyleRefinement::default().w_full().h(height).flex_none())
            }
            None => self.view.clone().into_any_element(),
        };
        div()
            .relative()
            .w_full()
            .child(part)
            .child(measure)
            .into_any_element()
    }
}
