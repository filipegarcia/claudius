//! The Assets page (U12d): `app/[workspaceId]/assets/page.tsx` with
//! `components/files/FileGrid.tsx`, `components/files/FileDetail.tsx` and
//! `lib/client/useAssets.ts`, 1:1. The files Claudius indexed from the
//! chats' images (the project's, or every project's on the Account scope),
//! filtered by type and by a hash prefix or session id, newest first, 60 a
//! page with Load more; Re-index backfills from the transcripts. A tile
//! opens the detail: the picture, its metadata, the messages it appears in
//! (each a link to the chat at that message) and a delete after a confirm.
//!
//! - [`types`]: the rows as the page reads them, and its formats.
//! - [`page`]: the page as a model ([`page::AssetsPage`]).
//! - [`data`]: the requests ([`AssetsData`], [`TransportAssetsData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::AssetsScreen`]).

pub mod data;
pub mod fixture;
pub mod page;
pub mod types;
pub mod view;

pub use data::{AssetsData, TransportAssetsData};
pub use view::{AssetsEvent, AssetsScreen, RouteInfo};
