//! [`Overlay`]: the frame every overlay sits in (`Overlay.tsx`): the
//! full-window layer (dimmed, or click-through without a backdrop), the
//! panel hanging 8vh down, its header (the subtitle over the title, the
//! minimize and close buttons) and the scrolling body.
//!
//! Escape closes through the layer's key context ([`Dismiss`], bound in
//! [`CONTEXT`]): give the frame the focus handle of what it shows
//! ([`Overlay::track_focus`]) or focus a field in its body, so the key
//! reaches it. A click on the dimmed layer closes; a click on the panel
//! doesn't. The rules are [`crate::frame`]'s.
//!
//! Not drawn: the backdrop's blur (`backdrop-blur-sm`: GPUI has no
//! backdrop filter) and the `draggable` header (its clamp and drag rules
//! are ported in [`crate::frame`]; no overlay here is draggable yet).
//!
//! Accessibility (U22h): the panel is a `Dialog` named by its title
//! ([`Overlay::title`] given text, or [`Overlay::name`]), modal while it has
//! its backdrop (Overlay.tsx:26-31: without one the overlay is
//! non-modal). A modal panel is also gpui-base's focus trap, so Tab and
//! Shift-Tab (gpui-base `Root`'s) cycle through its own tab stops and never
//! reach the page under it; the TS has no trap (Overlay.tsx:125-132 only
//! handles Escape). The header's minimize and close buttons are
//! `pressable` Buttons named "Minimize" and "Close" (Overlay.tsx:174,
//! :183), with a 2 px inset accent ring on a keyboard focus.

use std::any::Any;
use std::rc::Rc;

use claudius_a11y::scroll::{self, FocusScroll as _};
use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use super::style::{Colors, h, icon, tagged};
use crate::frame::{FrameProps, SIDE_PADDING, top_offset};

gpui_kit::actions!(overlay, [Dismiss]);

/// The key context of the frame's layer.
pub const CONTEXT: &str = "ClaudiusOverlay";

/// A frame callback (close, minimize).
pub type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// An overlay's frame, built per render: `Overlay::new(…).title(…)
/// .child(…).render(window, cx)`.
pub struct Overlay {
    id: SharedString,
    props: FrameProps,
    colors: Colors,
    title: Option<AnyElement>,
    /// The panel's accessible name: the title's text, or [`Self::name`].
    name: Option<SharedString>,
    subtitle: Option<SharedString>,
    /// A subtitle drawn as given (`subtitle` as a node, U28a).
    subtitle_element: Option<AnyElement>,
    on_close: Handler,
    on_minimize: Option<Handler>,
    focus: Option<FocusHandle>,
    children: Vec<AnyElement>,
}

impl Overlay {
    /// A frame whose elements' test selectors start with `id` (the panel is
    /// `id`, the layer `{id}-backdrop`, the close button `{id}-close`).
    pub fn new(
        id: impl Into<SharedString>,
        props: FrameProps,
        colors: Colors,
        on_close: Handler,
    ) -> Self {
        Overlay {
            id: id.into(),
            props,
            colors,
            title: None,
            name: None,
            subtitle: None,
            subtitle_element: None,
            on_close,
            on_minimize: None,
            focus: None,
            children: Vec::new(),
        }
    }

    /// The header's title. Given as text (`&'static str`, `String`,
    /// `SharedString`), it also names the dialog; a title that is an
    /// element doesn't (give the name with [`Self::name`]).
    pub fn title(mut self, title: impl IntoElement + 'static) -> Self {
        if self.name.is_none() {
            self.name = text_of(&title);
        }
        self.title = Some(title.into_any_element());
        self
    }

    /// The dialog's accessible name, over the title's text.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The line over the title; "Claudius" when none is given
    /// (Overlay.tsx:167, `subtitle ?? "Claudius"`). Drawn upper-cased.
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// A subtitle that is a node (`BashViewer`'s status chip, elapsed time
    /// and id), drawn in the subtitle's line as given: GPUI has no
    /// `uppercase`, so the caller upper-cases its text ([`caps`]). Wins
    /// over [`Self::subtitle`].
    pub fn subtitle_element(mut self, subtitle: impl IntoElement) -> Self {
        self.subtitle_element = Some(subtitle.into_any_element());
        self
    }

    /// `onMinimize`: the header's minimize button.
    pub fn on_minimize(mut self, f: Handler) -> Self {
        self.on_minimize = Some(f);
        self.props.minimizable = true;
        self
    }

    /// The focus the panel tracks, so Escape reaches the frame while
    /// nothing inside it has focus.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn render(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let Overlay {
            id,
            props,
            colors: c,
            title,
            name,
            subtitle,
            subtitle_element,
            on_close,
            on_minimize,
            focus,
            children,
        } = self;
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let button = |name: &'static str, label: &'static str, sel: String, f: Handler| {
            let id = SharedString::from(sel);
            div()
                .id(id.clone())
                .debug_selector(move || id.to_string())
                // Overlay.tsx:174, :183: `aria-label="Minimize"` / "Close".
                .pressable(Role::Button, label, c.accent)
                .flex_none()
                .rounded(px(4.))
                .p(px(4.))
                .cursor_pointer()
                .hover(|d| d.bg(h(c.panel_2)))
                .children(icon(name, 16., h(c.muted)))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    f(window, cx)
                })
                .a11y()
        };
        let subtitle = match subtitle_element {
            Some(el) => el,
            None => caps(subtitle.as_deref().unwrap_or("Claudius")).into_any_element(),
        };
        let header = div()
            .flex()
            .flex_none()
            .items_start()
            .gap(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(12.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .debug_selector({
                                let id = id.clone();
                                move || format!("{id}-subtitle")
                            })
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(h(c.muted))
                            .child(subtitle),
                    )
                    .child(
                        div()
                            .debug_selector({
                                let id = id.clone();
                                move || format!("{id}-title")
                            })
                            .mt(px(2.))
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .children(title),
                    ),
            )
            .when_some(on_minimize, |d, f| {
                // `title="Minimize"`: the close button has no tooltip.
                d.child(
                    button("Minus", "Minimize", format!("{id}-minimize"), f).tooltip(
                        |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Minimize").build(window, cx)
                        },
                    ),
                )
            })
            .child(button(
                "X",
                "Close",
                format!("{id}-close"),
                on_close.clone(),
            ));
        let body_scroll =
            scroll::area_handle(SharedString::from(format!("{id}-body-scroll")), window, cx);
        let panel = tagged(id.clone())
            .w(px(props.panel_width(vw)))
            // The layer is as wide as its pane, which a split view makes
            // narrower than the window.
            .max_w_full()
            .max_h(px(props.max_height(vh)))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(PANEL_RADIUS))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .text_color(h(c.foreground))
            .shadow_2xl()
            // A click on the panel stays on the panel (`stopPropagation`):
            // it occludes the layer under it.
            .occlude()
            .role(Role::Dialog)
            .when_some(name, |d, name| d.aria_label(name))
            .child(header)
            .child(
                tagged(format!("{id}-body"))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    // U22k2a: Tab shows the control it focuses. The offset
                    // lasts as long as the overlay is drawn.
                    .scroll_focus_into_view(&body_scroll)
                    .children(children)
                    // Overlay.tsx:188. Only overflowing bodies without a
                    // Tab stop of their own (e.g. Context) become stops.
                    .keyboard_scroll(c.accent),
            );
        let panel = if props.layer_takes_pointer() {
            // Modal: a focus trap. Its container focus is the overlay's own
            // (Escape's), or one the frame keeps while it is drawn.
            let trap = focus.unwrap_or_else(|| {
                window
                    .use_keyed_state(SharedString::from(format!("{id}-trap")), cx, |_, cx| {
                        cx.focus_handle()
                    })
                    .read(cx)
                    .clone()
            });
            panel
                .focus_trap(id.clone(), &trap)
                .a11y_modal(true)
                .into_any_element()
        } else {
            panel
                .when_some(focus, |d, f| d.track_focus(&f))
                .a11y()
                .into_any_element()
        };
        let escape = on_close.clone();
        tagged(format!("{id}-backdrop"))
            .key_context(CONTEXT)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(top_offset(vh)))
            .px(px(SIDE_PADDING))
            .on_action(move |_: &Dismiss, window, cx| {
                if props.escape_closes() {
                    escape(window, cx);
                } else {
                    cx.propagate();
                }
            })
            .when(props.layer_takes_pointer(), |d| {
                d.bg(gpui_kit::black().opacity(0.6)).occlude()
            })
            .when(props.backdrop_click_closes(), |d| {
                d.on_click(move |_, window, cx| on_close(window, cx))
            })
            .child(panel)
            .into_any_element()
    }
}

/// The header's subtitle as the TS draws it: `uppercase` text.
pub fn caps(text: &str) -> SharedString {
    text.to_uppercase().into()
}

/// A title's text, when it is given as text.
fn text_of<T: 'static>(title: &T) -> Option<SharedString> {
    let any = title as &dyn Any;
    if let Some(s) = any.downcast_ref::<&'static str>() {
        Some(SharedString::from(*s))
    } else if let Some(s) = any.downcast_ref::<String>() {
        Some(SharedString::from(s.clone()))
    } else {
        any.downcast_ref::<SharedString>().cloned()
    }
}

/// Overlay.tsx rounded-xl.
pub(super) const PANEL_RADIUS: f32 = 12.;

#[cfg(test)]
mod tests {
    use gpui_kit::{SharedString, div};

    use super::text_of;

    #[test]
    fn a_text_title_names_the_dialog_and_an_element_does_not() {
        assert_eq!(text_of(&"Skills"), Some("Skills".into()));
        assert_eq!(text_of(&String::from("Diff")), Some("Diff".into()));
        assert_eq!(
            text_of(&SharedString::from("Context")),
            Some("Context".into())
        );
        assert_eq!(text_of(&div()), None);
    }
}
