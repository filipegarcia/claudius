//! The native UI's accessibility toolkit (U22c), on the AccessKit support
//! built into the pinned gpui-pre 0.3.12 (`accesskit` 0.24, macOS through
//! `accesskit_macos`). The rest of U22 (U22d–U22m) converts the pages with
//! it.
//!
//! - [`press`]: [`Pressable::pressable`] makes a `Stateful<Div>` a control
//!   VoiceOver and the keyboard reach: its role and name, focusable and a
//!   tab stop, and the React UI's `focus-visible:ring-2
//!   ring-[var(--accent)]` ([`Ring`]: inside the control's edge, or
//!   outside it for a control its content covers, [`Place`]). GPUI already
//!   turns Enter and Space on a focused element into a click (gpui-pre
//!   `elements/div.rs` ~3077-3135, on the key's release), so a pressable
//!   needs no key handler, and focuses one on a mouse press, as Chromium
//!   focuses a pressed button: one rule for every page (U22j2). Also
//!   [`Pressable::toggle`] (a switch or checkbox's state) and
//!   [`Pressable::disclosure`] (`aria-expanded`), and
//!   [`Pressable::clickable_or_disabled`] /
//!   [`Pressable::pressable_or_disabled`] for a `<button disabled>`: marked
//!   disabled, out of the Tab order and unclickable while disabled
//!   (T07b2d6).
//! - [`extra`]: [`A11yExtra`], a wrapper element (gpui-base's
//!   `a11y_disabled.rs` pattern) that writes what GPUI's builder API lacks:
//!   live (polite / assertive), modal, disabled, busy, invalid, required.
//! - [`announce`]: [`Announcer`], the chat's screen-reader announcer
//!   (`ChatSurface.tsx` ~1918-1934): a visually hidden Status node, polite
//!   or assertive, whose value is the message; cleared first so the same
//!   message is read again, set 100 ms later, cleared 5 s after that.
//! - [`probe`]: what a headless test can see of an element's AccessKit node
//!   without an assistive technology connected: the probe builds the
//!   node an element would contribute through the public `a11y_role()` +
//!   `write_a11y_info()` (as gpui-base's `test_support.rs` does), either
//!   from an element in hand ([`probe::node_of`]) or as drawn in a window
//!   ([`probe::find`], for elements wrapped in [`A11yExtra`] or
//!   [`probe::Probe`]). See [`probe`] for what it can't see.
//!   With the crate's `test-support` feature it also reads the text fields
//!   and sliders gpui-component draws ([`probe::fields`], U22h5;
//!   [`probe::sliders`], U22k4b).
//! - [`tree`]: [`Tree`], the window's whole accessibility tree once a test
//!   connects an assistive technology (U22n, the vendored gpui-pre's
//!   `simulate_a11y_activation`), and its text for whole-window goldens.
//! - [`scroll`]: a control Tab focuses is scrolled into view, inside a
//!   scroll area marked with [`FocusScroll::scroll_focus_into_view`]
//!   (U22k2).
//! - [`scroller`]: Chromium's keyboard-focusable scrollers,
//!   [`A11yExtra::keyboard_scroll`]: a scroll area that overflows with
//!   nothing focusable inside is a Tab stop whose keys scroll it
//!   (U22k2d1b).
//! - [`hold`]: a scroll area keeps the rows on screen in place while its
//!   content changes above them, as a browser's scroll anchoring does: its
//!   rows are wrapped in [`held_row`] (GF633).
//! - [`tab`]: [`tab_leaves`], so that Tab and Shift-Tab leave a multi-line
//!   text field instead of indenting it, and stay inside a modal (U22i1).
//! - [`tab_order`]: [`tab_order::tab_anchor`] and
//!   [`tab_order::at_tab_anchor`], so an element drawn over others keeps its
//!   Tab stops in its document place (U22e2a1).
//! - [`block`]: [`BlockA11y`], [`Plan`], [`A11yNode`], [`Kind`], and [`encode`]
//!   for opaque text blocks (such as `TextView`) that emit no GPUI
//!   accessibility nodes of their own (U22f / U22f5).
//! - [`pane`]: [`PaneExt::pane`], the React UI's `data-pane-name` on an
//!   element, and [`pane::collect`], the element that reads the named
//!   regions a frame drew (the pane-name overlay, U32).
//!
//! The `test-support` feature is for `[dev-dependencies]` only. It turns
//! gpui-kit's own `test-support` on, and with it every [`A11yExtra`] around
//! a `Stateful<Div>` is also seen by gpui-kit's test queries (U21b1).
//!
//! The ratchet (`tests/ratchet.rs`) counts each crate's `.on_click(` on
//! elements that are neither pressable nor a gpui-base control, against a
//! checked-in table that may only fall.

pub mod announce;
pub mod block;
pub mod extra;
pub mod hold;
pub mod list_rows;
pub mod pane;
pub mod press;
pub mod probe;
#[cfg(feature = "test-support")]
pub mod redraw;
pub mod rows;
pub mod scroll;
pub mod scroller;
pub mod tab;
pub mod tab_order;
pub mod table;
pub mod tree;

pub use announce::{Announcer, Politeness};
pub use block::{A11yNode, BlockA11y, CodePart, Kind, Plan, block_a11y, code_part};
pub use extra::{A11yExt, A11yExtra, Message, Messages};
pub use gpui_kit::Role;
pub use gpui_kit::accesskit::{Invalid, Live, Toggled};
pub use hold::{HeldRow, held_row};
pub use list_rows::{ListRow, ListRows};
pub use pane::{Pane, PaneExt, PaneRect};
pub use press::{Place, Pressable, Ring};
pub use rows::{LongList, Rows};
pub use scroll::{FocusField, FocusScroll, FocusScrolled, area_handle, field};
pub use scroller::scroll_by_key;
pub use tab::tab_leaves;
pub use tree::Tree;
