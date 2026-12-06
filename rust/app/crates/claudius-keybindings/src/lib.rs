//! The Keybindings page (U13h): `app/[workspaceId]/keybindings/page.tsx`,
//! 1:1. The Claude Code CLI's `~/.claude/keybindings.json` (not the native
//! app's own shortcuts): its bindings as a form (chord, key, command, when,
//! args JSON; Add, Remove) or the whole file as raw JSON, saved back through
//! `PUT /api/keybindings`, with the CLI's warning under a key or chord that
//! has a space next to a `+` (CC 2.1.293).
//!
//! - [`types`]: the JSON as the page reads it, the key warning and the
//!   labels.
//! - [`page`]: the page as a model ([`page::KeybindingsPage`]).
//! - [`data`]: the requests ([`KeybindingsData`],
//!   [`TransportKeybindingsData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::KeybindingsScreen`]).

pub mod data;
pub mod fixture;
pub mod page;
pub mod types;
pub mod view;

pub use data::{KeybindingsData, TransportKeybindingsData};
pub use view::{KeybindingsEvent, KeybindingsScreen};
