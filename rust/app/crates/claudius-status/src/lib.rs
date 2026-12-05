//! The chat's status line (U09a): `components/chat/StatusLine.tsx`, the
//! `ModeSelector` it mounts, and the model picker's model / effort /
//! Dynamic Workflows / fast rows (`components/panels/widgets/ModelPicker.tsx`,
//! the SessionCard's popover in the React app, opened here from the status
//! line's model chip), over claudius-client's `ChatState`.
//!
//! - [`line`]: the status line's segments as data ([`line::status_line`]
//!   over [`line::StatusProps`], what `ChatSurface` passes it), with the
//!   helpers it calls (`workingStatusLabel`, `worktreeBadge`,
//!   `modelDeprecationDate`, `fastModeDisabledReasonLabel`,
//!   `formatClockTime`, the cost / context formatting).
//! - [`modes`]: the permission modes, their menu and the Shift+Tab cycle.
//! - [`picker`]: the model picker's rows and choices, and the settings and
//!   context reads the status line makes; [`advisor`] its advisor section
//!   and [`more`] its "More models" (U09d).
//! - [`compact`]: the Compact button's `compacting` latch (U09h).
//! - [`target`]: [`target::StatusTarget`], what it reads and calls;
//!   [`target::FixtureStatus`] for the tests and the screenshots.
//! - [`seams`] (U09c): the done time's clock settings, the workspace chip,
//!   the session picker, the agent picker's menu, the focus toggle and
//!   copy session ID; [`notify`] the notification menu; [`verbose`] the
//!   verbosity selector.
//! - [`view`]: [`view::StatusLineView`], on screen, and [`seams_view`] the
//!   seams' triggers and menus.
pub mod advisor;
pub mod compact;
pub mod line;
pub mod modes;
pub mod more;
pub mod notify;
pub mod picker;
pub mod seams;
pub mod seams_view;
pub mod target;
pub mod tone;
pub mod verbose;
pub mod view;

pub use target::{Act, FixtureStatus, StatusTarget};
pub use view::{StatusEvent, StatusHost, StatusLineView};
