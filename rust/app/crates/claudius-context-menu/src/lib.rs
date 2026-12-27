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
//! Text fields need no hook either: [`init`] makes [`native::field_menu`]
//! the menu gpui-kit's `Input` pops up on a right click in every field
//! without one of its own (U18c1b): the spelling rows over a marked word,
//! Cut / Copy / Paste / Select All (the field's own `input::*` actions, as
//! the key bindings and the Edit menu dispatch them), and the selection's
//! moves over a selection (U18c3).
//!
//! [`spelling`] (U18c1a) is the spelling service: the OS's spell checker
//! (`NSSpellChecker`) behind gpui-base's `SpellChecker` trait, which the
//! inputs underline with and the field menu asks for corrections.
//!
//! [`keys`] (U22h) opens a menu from the keyboard: Shift-F10 and
//! VoiceOver's show-menu action, through [`MenuKeys::on_show_menu`].
//!
//! [`links`] (U18c4) holds the two doors to the OS's URL handler that every
//! crate opens a URL through: [`open_external`] (a URL from content: only
//! http, https and mailto) and [`open_app_url`] (a URL the app builds, in
//! the schemes its caller names).

pub mod keys;
pub mod links;
pub mod native;
pub mod rules;
pub mod spelling;

pub use keys::{MenuKeys, SHOW_MENU_KEY, ShowMenu};
pub use links::{open_app_url, open_external, safe_external_url};
pub use native::{
    ClickRouter, click_link, field_menu, field_target, init, on_link_click, set_click_opener, show,
    show_input_menu, show_selection_menu,
};
pub use rules::{Command, EditFlags, Entry, Host, Target, build};
