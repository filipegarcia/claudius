//! The right-click menu from the keyboard (U22h): a menu that only a right
//! click opens is out of reach for a keyboard-only or VoiceOver user.
//!
//! - **Shift-F10** dispatches [`ShowMenu`] ([`crate::init`] binds it,
//!   [`SHOW_MENU_KEY`]): the context-menu key of Windows and GTK, which
//!   Chromium honours on every platform, so the TS app had it in Electron.
//! - **VoiceOver's show-menu command** (VO-Shift-M) is AccessKit's
//!   `ShowContextMenu` action on the focused node.
//!
//! An element with a right-click menu opens it from both with
//! [`MenuKeys::on_show_menu`], handing it the point to pop it up at
//! ([`anchor`]); the right click keeps its own handler. The menu itself is
//! the same `NativeMenu` (an `NSMenu`), which takes the keyboard once open.

use std::rc::Rc;

use gpui_kit::{
    App, Bounds, KeyBinding, Pixels, Point, StatefulInteractiveElement, Window, accesskit::Action,
    point, px,
};

gpui_kit::actions!(
    context_menu,
    [
        /// The keyboard's context-menu key ([`SHOW_MENU_KEY`]): open the
        /// focused element's right-click menu.
        ShowMenu
    ]
);

/// The keystroke that opens the focused element's menu.
pub const SHOW_MENU_KEY: &str = "shift-f10";

/// How far in from the window's corner a keyboard-opened menu pops up when
/// the pointer is outside the window.
pub const CORNER_INSET: f32 = 8.;

/// Binds [`SHOW_MENU_KEY`] to [`ShowMenu`] app-wide (no key context: the
/// focused element's handler, if any, takes it). [`crate::init`] calls it.
pub fn bind(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(SHOW_MENU_KEY, ShowMenu, None)]);
}

/// Where a menu opened from the keyboard pops up: at the pointer while it
/// is over the window (as a right click there would), else near the
/// window's top-left corner. An action handler doesn't know the focused
/// element's bounds.
pub fn anchor(window: &Window) -> Point<Pixels> {
    let at = window.mouse_position();
    let size = window.viewport_size();
    anchor_in(at, Bounds::new(point(px(0.), px(0.)), size))
}

/// [`anchor`] over a pointer position and the window's bounds.
pub fn anchor_in(pointer: Point<Pixels>, window: Bounds<Pixels>) -> Point<Pixels> {
    if window.contains(&pointer) {
        pointer
    } else {
        window.origin + point(px(CORNER_INSET), px(CORNER_INSET))
    }
}

/// A menu opener: gets the point to pop the menu up at.
pub type Opener = dyn Fn(Point<Pixels>, &mut Window, &mut App);

/// Opens an element's right-click menu from the keyboard: see the
/// [module docs](self).
pub trait MenuKeys: StatefulInteractiveElement + Sized {
    /// `menu` runs on [`ShowMenu`] (Shift-F10) while the focus is in this
    /// element, and on VoiceOver's show-menu action on its node (give the
    /// element a role, so it has one).
    fn on_show_menu(self, menu: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        let menu: Rc<Opener> = Rc::new(menu);
        let by_key = menu.clone();
        // An action stops at its first handler (GPUI's bubble phase), so
        // the innermost element with a menu opens it.
        self.on_action(move |_: &ShowMenu, window, cx| {
            by_key(anchor(window), window, cx);
        })
        .on_a11y_action(Action::ShowContextMenu, move |_, window, cx| {
            menu(anchor(window), window, cx);
        })
    }
}

impl<E: StatefulInteractiveElement> MenuKeys for E {}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::size;

    #[test]
    fn a_keyboard_menu_pops_up_at_the_pointer_inside_the_window_else_by_its_corner() {
        let win = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
        assert_eq!(
            anchor_in(point(px(120.), px(40.)), win),
            point(px(120.), px(40.))
        );
        assert_eq!(
            anchor_in(point(px(-5.), px(40.)), win),
            point(px(8.), px(8.))
        );
        assert_eq!(
            anchor_in(point(px(900.), px(700.)), win),
            point(px(8.), px(8.))
        );
    }
}
