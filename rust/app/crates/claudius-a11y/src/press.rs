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
//! - The ring only shows on a keyboard focus (`focus_visible`, CSS's
//!   `:focus-visible`), never on a click.
//! - `on_click` also gives the node AccessKit's Click action, so VoiceOver's
//!   VO-Space presses it.
//! - With your own `track_focus(&handle)`, make the handle itself a tab stop
//!   (`cx.focus_handle().tab_stop(true)`): GPUI applies the builder's
//!   `tab_stop` only to the handle it creates for a `focusable()` element
//!   (gpui-pre `div.rs` ~2306-2320).

use claudius_gpui_theme::{ThemeName, hsla};
use claudius_theme::{Rgba, Theme as Tokens};
use gpui_kit::{
    BoxShadow, Hsla, Role, SharedString, StatefulInteractiveElement, StyleRefinement, Styled,
    accesskit::Toggled, px,
};

/// The focus ring's width: Tailwind's `ring-2`.
pub const RING_WIDTH: f32 = 2.;

/// The keyboard focus ring's colour: the palette's `--accent`, as the React
/// UI's `focus-visible:ring-[var(--accent)]` (and gpui-component's `ring`,
/// which `claudius-gpui-theme` maps to the same token).
///
/// GPUI's `focus_visible` takes the style when the element is built, where
/// there is no `App` to read the theme from, so the colour comes in: a
/// [`ThemeName`] (what the pages carry), a palette colour or a GPUI one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring(pub Hsla);

impl Ring {
    /// The palette's accent.
    pub fn of(theme: ThemeName) -> Ring {
        Ring(hsla(Tokens::of(theme).palette.accent))
    }

    /// Tailwind's `ring-2`: a 2 px `box-shadow` spread outside the border box,
    /// unblurred, so it takes no layout space.
    pub fn style(self, s: StyleRefinement) -> StyleRefinement {
        s.shadow(vec![
            BoxShadow::new(px(0.), px(0.), self.0).spread_radius(px(RING_WIDTH)),
        ])
    }
}

impl From<ThemeName> for Ring {
    fn from(theme: ThemeName) -> Ring {
        Ring::of(theme)
    }
}

impl From<Hsla> for Ring {
    fn from(c: Hsla) -> Ring {
        Ring(c)
    }
}

impl From<Rgba> for Ring {
    fn from(c: Rgba) -> Ring {
        Ring(hsla(c))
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
        self.role(role)
            .aria_label(label)
            .focusable()
            .tab_stop(true)
            .focus_visible(move |s| ring.style(s))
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
