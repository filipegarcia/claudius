//! The Agents page (U13d): `app/[workspaceId]/agents/page.tsx`, 1:1. The
//! subagent files (`.claude/agents/*.md`) of one scope at a time (the
//! header's Workspace / Account toggle: the project's or the user's), a
//! search over name, description, model and tools, and an editor for the
//! opened file (save, delete after a confirm, the "Isolated worktree"
//! toggle of `lib/client/agent-frontmatter.ts`); "New agent" asks for a
//! file name and writes the template. A banner under the header lists the
//! agents the SDK reports for the workspace's live session.
//!
//! - [`types`]: the JSON as the page reads it, the labels and the row
//!   helpers (meta badges, search).
//! - [`frontmatter`]: the `isolation: worktree` flag's surgical edit.
//! - [`page`]: the page as a model ([`page::AgentsPage`]).
//! - [`data`]: the requests ([`AgentsData`], [`TransportAgentsData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::AgentsScreen`]).

pub mod data;
pub mod fixture;
pub mod frontmatter;
pub mod page;
pub mod types;
pub mod view;

pub use data::{AgentsData, TransportAgentsData};
pub use view::{AgentsEvent, AgentsScreen, RouteInfo};
