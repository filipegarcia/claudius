//! The Memory page (U13f): `app/[workspaceId]/memory/page.tsx`, 1:1. Three
//! sections side by side under a header with the Workspace / Account
//! toggle and a search over file names:
//! - CLAUDE.md: a tab per scope (`account` the user's, `workspace` the
//!   project's three), its path (and the AGENTS.md fallback badge), the
//!   read-only notices (CC 2.1.326), an editor with Save, and the resolved
//!   hierarchy with its imports;
//! - Auto-memory: the project's memory files (`MEMORY.md` read-only), a
//!   create form deriving the filename from the type and name, an edit form
//!   over the frontmatter (type, description, body), delete after a
//!   confirm;
//! - Rules: one scope's `.claude/rules/*.md`, plain create / edit / delete.
//!
//! - [`types`]: the JSON as the page reads it, the labels and the helpers.
//! - [`page`]: the page as a model ([`page::MemoryPage`]).
//! - [`data`]: the requests ([`MemoryData`], [`TransportMemoryData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::MemoryScreen`]).

pub mod data;
pub mod fixture;
pub mod page;
pub mod types;
pub mod view;

pub use data::{MemoryData, TransportMemoryData};
pub use view::{MemoryEvent, MemoryScreen, RouteInfo};
