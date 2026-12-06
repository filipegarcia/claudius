//! The native Cost page (U14a): `app/[workspaceId]/cost/page.tsx` and the
//! components it mounts (`CostChart`, `SessionCostTable`, `ModelBreakdown`,
//! `LoopsBreakdown`, `LimitsPanel`, `ScopeToggle`) with their hooks
//! (`useCost`, `useLimits`, `useActiveCwd`).
//!
//! The rules are pure ([`page::CostPage`], the formats in [`format`], each
//! citing its TS); [`data::CostData`] is the page's fetches (live over a
//! `claudius_transport::Transport`, or [`fixture::FixtureCostData`]);
//! [`view::CostScreen`] is the GPUI screen.

pub mod data;
pub mod fixture;
pub mod format;
pub mod page;
pub mod types;
pub mod view;

pub use data::{CostData, TransportCostData};
pub use view::{CostEvent, CostScreen, RouteInfo};
