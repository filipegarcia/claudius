//! A pressable control: the role and name VoiceOver reads, a keyboard tab
//! stop, and the accent focus ring.
//!
//! The React UI gets all of this from a `<button aria-label=…>`; a GPUI
//! `div().id(..).on_click(..)` has none of it: no AccessKit node (no role),
//! no name, and Tab never reaches it. [`Pressable::pressable`] adds them:
//!
//! ```ignore
//! div()
//!     .id("refresh")
//!     .pressable(Role::Button, "Refresh", theme)
//!     .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
//! ```
//!
//! - Enter and Space on the focused control click it: GPUI does that for
//!   every focused element with click listeners (gpui-pre `div.rs`
//!   ~3077-3135: the key's release fires a `ClickEvent::Keyboard` when focus
//!   didn't move since its press). Don't add key handlers for it.
//! - A mouse press focuses it, with any button, as Chromium focuses a
//!   pressed `<button>` (also out of a text field): GPUI's own mouse-down
//!   listener on a focusable element (gpui-pre `div.rs` ~2838, the
//!   innermost one under the pointer). This is the one rule for every page
//!   (U22j2), so a page doesn't stop it (no `prevent_default` on the
//!   control's mouse down). A press on no control focuses the nearest
//!   element that tracks the focus, the page's or the shell's root, as a
//!   press on the body blurs to it. The exceptions are deliberate and
//!   named where they are made: the composer's and the shell's controls
//!   leave the focus in the box (U22g's `KeepsFocus`, U22d), and the items
//!   of a composite whose owner holds the focus for them (Git's change
//!   rows and row menu, whose ↑ / ↓ walk a selection or an active item)
//!   give the press to the owner.
//! - The ring only shows on a keyboard focus (`focus_visible`, CSS's
//!   `:focus-visible`), never on a click. It is drawn inside the control
//!   unless the [`Ring`] is [`Ring::outer`]: see [`Place`].
//! - `on_click` also gives the node AccessKit's Click action, so VoiceOver's
//!   VO-Space presses it.
//! - Inside a scroll area that follows the keyboard
//!   ([`crate::FocusScroll::scroll_focus_into_view`]), a control Tab focuses
//!   is scrolled into view, when its chain ends in a [`crate::A11yExtra`]
//!   (`.a11y()`, …): see [`crate::scroll`].
//! - With your own `track_focus(&handle)`, make the handle itself a tab stop
//!   (`cx.focus_handle().tab_stop(true)`): GPUI applies the builder's
//!   `tab_stop` only to the handle it creates for a `focusable()` element
//!   (gpui-pre `div.rs` ~2306-2320).
//!
//! # Disabled controls (T07b2d6)
//!
//! A React `<button disabled>` keeps its role and name, is marked disabled,
//! and is neither focusable nor clickable: Tab and Shift-Tab pass it by,
//! and it is a stop again once enabled. A pressable that only adds
//! `.a11y_disabled(true)` stays a focusable Tab stop. For a control the TS
//! disables, use [`Pressable::clickable_or_disabled`] (it takes the click,
//! wired only while enabled) or, for a helper whose caller adds the click,
//! [`Pressable::pressable_or_disabled`]:
//!
//! ```ignore
//! div()
//!     .id("send")
//!     .when(busy, |d| d.opacity(0.4))
//!     .clickable_or_disabled(busy, Role::Button, "Send", theme, cx.listener(Self::send))
//! ```
//!
//! **Its place while disabled.** Chromium blurs a focused button that goes
//! disabled (and one a mouse press lands on) but keeps its sequential focus
//! navigation starting point on it: Tab goes on after it, Shift-Tab before
//! it. So a disabled control keeps its focus handle as no Tab stop (GPUI
//! orders such a handle without stopping on it, gpui-pre `tab_stop.rs`):
//! the keyboard passes it by, a focus it held (or a mouse press gives it)
//! stays in its place, and Tab and Shift-Tab go on from there, with no ring
//! and nothing to click. Assistive technology isn't told it is focusable
//! ([`crate::extra::Extra::focus_hidden`]). One difference stays: once
//! enabled again a control that kept the focus has it (and the ring, after
//! a key), where Chromium's focus stayed on the body. (A control that goes
//! away under the focus leaves its place behind too: the vendored GPUI
//! window keeps it, T07b2d6b, `tests/disabled.rs`.)

use claudius_gpui_theme::{ThemeName, hsla};
use claudius_theme::{Rgba, Theme as Tokens};
use gpui_kit::{
    App, BoxShadow, ClickEvent, CursorStyle, Hsla, Role, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, Window, accesskit::Toggled, px,
};

use crate::{A11yExtra, scroll};

/// The focus ring's width: Tailwind's `ring-2`, and about what Chromium's
/// default `:focus-visible` outline draws on the React UI's buttons that
/// set no ring of their own.
pub const RING_WIDTH: f32 = 2.;

/// Which side of a control's edge its [`Ring`] is drawn on.
///
/// GPUI has no outline, and it paints an outer `box-shadow` as a filled box
/// under the element (gpui-pre `Style::paint`: `paint_drop_shadows` before
/// the background, not cut to outside the border box as CSS cuts it). So an
/// outer ring is a ring only where the control hides the box under it, and
/// on a control without an opaque background it fills the whole control
/// with the ring's colour (U22c3). An inset shadow is painted over the
/// background and cut to the element, so it is a ring on any background,
/// but under the children.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// Tailwind's `ring-2 ring-inset`: along the inside of the edge. Right
    /// for a transparent, translucent or filled control whose content
    /// leaves its edge free (a text or icon button, a row). The default.
    #[default]
    Inset,
    /// Tailwind's `ring-2`: around the outside of the edge, as the React
    /// UI's `focus-visible:ring-2 focus-visible:ring-[var(--accent)]` on
    /// its image buttons (UserMessage.tsx:280, PromptInput.tsx:1980,
    /// FilePreview.tsx:79, Markdown.tsx:258). Only for a control that is
    /// opaque over its whole box: one whose content covers it (a
    /// thumbnail, an icon tile), where an inset ring would be hidden, or
    /// one with an opaque background.
    Outer,
}

/// The keyboard focus ring: its colour and its [`Place`].
///
/// The colour is the palette's `--accent`, as the React UI's
/// `focus-visible:ring-[var(--accent)]` (and gpui-component's `ring`, which
/// `claudius-gpui-theme` maps to the same token). GPUI's `focus_visible`
/// takes the style when the element is built, where there is no `App` to
/// read the theme from, so the colour comes in: a [`ThemeName`] (what the
/// pages carry), a palette colour or a GPUI one. Each of them converts to
/// an inset ring; [`outer`](Self::outer) moves it outside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub color: Hsla,
    pub place: Place,
}

impl Ring {
    /// The palette's accent, inset.
    pub fn of(theme: ThemeName) -> Ring {
        Ring::from(hsla(Tokens::of(theme).palette.accent))
    }

    /// The same ring around the outside of the control: see
    /// [`Place::Outer`] for the controls it is right for.
    pub fn outer(self) -> Ring {
        Ring {
            place: Place::Outer,
            ..self
        }
    }

    /// The ring as a style: one 2 px unblurred `box-shadow` (so it takes no
    /// layout space), inset or not by its [`Place`].
    pub fn style(self, s: StyleRefinement) -> StyleRefinement {
        let ring = BoxShadow::new(px(0.), px(0.), self.color).spread_radius(px(RING_WIDTH));
        s.shadow(vec![match self.place {
            Place::Inset => ring.inset(),
            Place::Outer => ring,
        }])
    }
}

impl From<ThemeName> for Ring {
    fn from(theme: ThemeName) -> Ring {
        Ring::of(theme)
    }
}

impl From<Hsla> for Ring {
    fn from(color: Hsla) -> Ring {
        Ring {
            color,
            place: Place::Inset,
        }
    }
}

impl From<Rgba> for Ring {
    fn from(c: Rgba) -> Ring {
        Ring::from(hsla(c))
    }
}

/// Makes an element with an id a control: see the [module docs](self).
pub trait Pressable: StatefulInteractiveElement + Styled + Sized {
    /// The `role` and its name (`aria_label`), focusable and a tab stop, and
    /// the [`Ring`] on a keyboard focus.
    ///
    /// The name is what VoiceOver reads; use the React control's
    /// `aria-label` (or its text, or its `title` for an icon button).
    fn pressable(self, role: Role, label: impl Into<SharedString>, ring: impl Into<Ring>) -> Self {
        let ring = ring.into();
        let mut this = self
            .role(role)
            .aria_label(label)
            .focusable()
            .tab_stop(true)
            .focus_visible(move |s| ring.style(s));
        // A browser's own cursors (GF577): the hand on a link, the arrow on a
        // `<button>`, whatever Tailwind's classes don't change.
        if role == Role::Link {
            let cursor = &mut this.interactivity().base_style.mouse_cursor;
            cursor.get_or_insert(CursorStyle::PointingHand);
        }
        // Tab's release arrives where the focus now is: inside a scroll
        // area that follows the keyboard, that scrolls this control into
        // view (see `crate::scroll`).
        let id = this.interactivity().element_id.clone();
        this.capture_key_up(move |event, window, cx| scroll::arm(&id, event, window, cx))
    }

    /// `<button disabled={disabled}>`, for a helper whose caller adds the
    /// click: enabled, [`pressable`](Self::pressable); disabled, the
    /// `role`, its name and AccessKit's disabled flag, no Tab stop, no ring
    /// and no Focus action, its focus handle kept only to hold its place
    /// (see the [module docs](self#disabled-controls-t07b2d6)). The caller
    /// adds `.on_click(..)` only while it is enabled;
    /// [`clickable_or_disabled`](Self::clickable_or_disabled) does that
    /// itself. Either way the element is in an [`A11yExtra`].
    fn pressable_or_disabled(
        self,
        disabled: bool,
        role: Role,
        label: impl Into<SharedString>,
        ring: impl Into<Ring>,
    ) -> A11yExtra<Self> {
        if disabled {
            // The handle GPUI makes for a focusable element takes its
            // `tab_stop` (`div.rs` ~2306-2320): ordered, never stopped on.
            let control = self
                .role(role)
                .aria_label(label)
                .focusable()
                .tab_stop(false);
            A11yExtra::new(control).a11y_disabled(true).focus_hidden()
        } else {
            A11yExtra::new(self.pressable(role, label, ring))
        }
    }

    /// `<button disabled={disabled} onClick={on_click}>`:
    /// [`pressable_or_disabled`](Self::pressable_or_disabled) with its
    /// click, wired only while it is enabled (a disabled control has no
    /// Click action either).
    fn clickable_or_disabled(
        self,
        disabled: bool,
        role: Role,
        label: impl Into<SharedString>,
        ring: impl Into<Ring>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> A11yExtra<Self> {
        let control = self.pressable_or_disabled(disabled, role, label, ring);
        if disabled {
            control
        } else {
            StatefulInteractiveElement::on_click(control, on_click)
        }
    }

    /// A switch or checkbox's state (`aria-checked` / `aria-pressed`): `true`
    /// / `false`, or `Toggled::Mixed`. Give the control
    /// [`pressable`](Self::pressable)`(Role::Switch | Role::CheckBox, …)`
    /// first.
    fn toggle(self, state: impl Into<Toggled>) -> Self {
        self.aria_toggled(state.into())
    }

    /// A disclosure's state (`aria-expanded`): whether what it shows and
    /// hides is shown.
    fn disclosure(self, expanded: bool) -> Self {
        self.aria_expanded(expanded)
    }
}

impl<E: StatefulInteractiveElement + Styled> Pressable for E {}
