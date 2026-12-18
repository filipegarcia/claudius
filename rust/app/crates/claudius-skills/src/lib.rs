//! The Skills page (U13c): `app/[workspaceId]/skills/page.tsx`, 1:1. The
//! skills of one scope at a time (the header's Workspace / Account toggle:
//! the project's `.claude/skills` or the user's `~/.claude/skills`), a
//! search over name, `SKILL.md` name, description and tools, and an editor
//! for the opened skill's `SKILL.md` (save, delete after a confirm); "New
//! skill" asks for a folder name and writes the template. A folder the
//! engine won't offer and a `SKILL.md` name it ignores are flagged, their
//! hidden characters shown as `‹U+XXXX›` tokens (CC 2.1.299).
//!
//! - [`types`]: the JSON as the page reads it, the labels and the name
//!   rules.
//! - [`page`]: the page as a model ([`page::SkillsPage`]).
//! - [`data`]: the requests ([`SkillsData`], [`TransportSkillsData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::SkillsScreen`]).

pub mod data;
pub mod fixture;
pub mod page;
pub mod types;
pub mod view;

pub use data::{SkillsData, TransportSkillsData};
pub use view::{RouteInfo, SkillsEvent, SkillsScreen};
