//! The overlays on screen: [`frame::Overlay`] (the shared frame),
//! [`palette::CommandPaletteView`] and [`help::HelpOverlayView`], light and
//! dark, after the React components' Tailwind classes.

pub mod context;
pub mod cost;
pub mod diff;
pub mod frame;
pub mod help;
pub mod mobile;
pub mod output_style;
pub mod palette;
pub mod rename;
pub mod skills;
pub mod status;
pub mod style;
pub mod transcript_search;
pub mod transcript_viewer;
pub mod worktrees;

/// What the context, skills and diff overlays ask of their host (U10b1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayEvent {
    Close,
}

use gpui_kit::{App, KeyBinding};

/// Binds Escape in every overlay's key context and the palette's arrows.
pub(crate) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", frame::Dismiss, Some(frame::CONTEXT)),
        KeyBinding::new("down", palette::SelectNext, Some(palette::CONTEXT)),
        KeyBinding::new("up", palette::SelectPrev, Some(palette::CONTEXT)),
    ]);
}
