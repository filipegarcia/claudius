//! The Schedule page (U14c): `app/[workspaceId]/schedule/page.tsx` and
//! `components/schedule/CronEditor.tsx`, 1:1. The session loops the agent
//! armed in live chats (with their countdowns and a cancel), the durable
//! jobs (on / off, the next fire or "Due", the last run), the new-job form
//! with its cron editor (presets, `describeCron`, the next five fires, the
//! effort levels, the "Discard unsaved changes?" guard), and a job's
//! detail: its stats, the "Last run didn't start" banner, Enable /
//! Disable, Run now, Delete, its runs (status, attached / unattended,
//! duration, cost, note) and a run's transcript, live over the run's
//! stream while it runs.
//!
//! - [`types`]: the JSON as the page reads it, and its small rules.
//! - [`describe`]: `describeCron` (cronstrue's English text).
//! - [`page`]: the page as a model ([`page::SchedulePage`]).
//! - [`data`]: the requests ([`ScheduleData`], [`TransportScheduleData`]).
//! - [`fixture`]: the data from memory.
//! - [`view`]: the page on screen ([`view::ScheduleScreen`]).

pub mod data;
pub mod describe;
pub mod fixture;
pub mod page;
pub mod types;
pub mod view;

pub use data::{ReadOnly, ScheduleData, TransportScheduleData};
pub use view::{ScheduleEvent, ScheduleScreen};
