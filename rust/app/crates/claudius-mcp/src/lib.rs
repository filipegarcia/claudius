//! The MCP page (U13a): `app/[workspaceId]/mcp/page.tsx` and its hook
//! `lib/client/useMcp.ts`, 1:1. The configured servers (user, project,
//! local) merged with the live session's connection states, sorted by name;
//! a row expands to its target, error, whitespace warnings, server info,
//! raw config and tools; the header reads, refreshes, reconnects every
//! failed server and opens the add form (stdio, or http / sse with
//! headers, env as a JSON object, the two capability checkboxes); a row
//! reconnects, enables / disables (with a live session) and removes (after
//! a confirm).
//!
//! - [`types`]: the JSON as the page reads it, and the row helpers.
//! - [`form`]: the add form's validation and the config it posts.
//! - [`page`]: the page and the hook as a model ([`page::McpPage`]).
//! - [`data`]: the requests ([`McpData`], [`TransportMcpData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::McpScreen`]).

pub mod data;
pub mod fixture;
pub mod form;
pub mod page;
pub mod types;
pub mod view;

pub use data::{McpData, TransportMcpData};
pub use view::{McpEvent, McpScreen, RouteInfo};
