//! The sessions browser (U11): `app/[workspaceId]/sessions/page.tsx` (the
//! list, its search, filters and row actions) and
//! `app/[workspaceId]/sessions/[id]/page.tsx` (one session's header,
//! actions and read-only transcript), over the [`data::SessionsData`]
//! trait.
//!
//! [`list::SessionsList`] and [`detail::SessionDetail`] hold the pages'
//! logic without GPUI, with the TS rules they rank and label by in
//! [`search`] and the transcript's rows and texts in [`transcript`];
//! [`view::SessionsScreen`] puts them on screen inside the shell, the
//! texts through claudius-chat's markdown ([`claudius_chat::markdown::MarkdownBlocks`]).
//! [`fixture::FixtureSessionsData`] answers from a JSON file;
//! [`live::TransportSessionsData`] sends each request to the engine's
//! routes. The rows' unread badges read the notifications center's map
//! ([`unread`]).

pub mod data;
pub mod detail;
pub mod fixture;
pub mod list;
pub mod live;
pub mod search;
pub mod transcript;
pub mod unread;
pub mod view;
