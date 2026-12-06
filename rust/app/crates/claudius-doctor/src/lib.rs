//! The native Doctor page (U14d): `app/doctor/page.tsx`, the checks of
//! `GET /api/doctor` (the runtime stats, "Checks" and the CC 2.1.283
//! "Prompt audit" section, grouped by `Check.category`), Re-run, the
//! per-check Fix (`POST /api/doctor/fix`) and the `?section=prompt-audit`
//! deep link.
//!
//! The rules are pure ([`page::DoctorPage`], each citing its TS);
//! [`data::DoctorData`] is the page's fetches (live over a
//! `claudius_transport::Transport`, or [`fixture::FixtureDoctorData`]);
//! [`view::DoctorScreen`] is the GPUI screen.

pub mod data;
pub mod fixture;
pub mod page;
pub mod types;
pub mod view;

pub use data::{DoctorData, TransportDoctorData};
pub use view::{DoctorEvent, DoctorScreen};
