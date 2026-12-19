//! The right-click menu (U18c): `electron/ipc/context-menu.ts`.
//!
//! Electron hands its `context-menu` listener what was clicked (a link, a
//! selection, an editable field with maybe a misspelt word) and pops up a
//! native menu built for it. Natively:
//!
//! - [`rules`] is `buildContextMenuTemplate`, pure: a [`Target`] in, the
//!   rows out.
//! - [`native`] shows them as gpui-kit's `NativeMenu` (an `NSMenu`, as
//!   Electron's `Menu.popup`), dispatching each item's action, and holds
//!   the handlers and the hooks a view plugs in: [`on_link_click`] for a
//!   `TextView`'s links, [`show_selection_menu`] for a right press over
//!   selected text.
//!
//! Text fields need no hook: gpui-kit's `Input` already pops up the native
//! Cut / Copy / Paste / Select All menu on a right click in every field,
//! dispatching the same `input::{Cut, Copy, Paste, SelectAll}` actions as
//! the key bindings and the Edit menu (see the crate's tests).
//!
//! [`keys`] (U22h) opens a menu from the keyboard: Shift-F10 and
//! VoiceOver's show-menu action, through [`MenuKeys::on_show_menu`].

pub mod keys;
pub mod native;
pub mod rules;
#[cfg(target_os = "macos")]
pub mod spelling;

pub use keys::{MenuKeys, SHOW_MENU_KEY, ShowMenu};
pub use native::{init, on_link_click, show, show_input_menu, show_selection_menu};
pub use rules::{Command, EditFlags, Entry, Host, Target, build};
