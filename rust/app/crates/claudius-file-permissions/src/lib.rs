//! macOS file-permission priming (U18f), as the Electron app has it:
//!
//! - [`priming`]: `electron/ipc/permission-priming.ts`, the IPC side of
//!   `window.claudius.permission.*` (`status`, `runScan`, `markSeen`):
//!   touch each TCC-protected folder once so macOS's "Files and Folders"
//!   prompts fire where the user expects them, and keep a show-once marker
//!   in the app's data dir. The folders are `CATEGORY_DIRS`
//!   (`lib/shared/tcc-protected.ts`, `claudius_core::tcc_protected`). The
//!   home root and the marker dir are parameters ([`priming::DiskPriming`]).
//! - [`modal`]: `FilePermissionsModal.tsx`'s phases, buttons and copy, and
//!   `FilePermissionsGate.tsx`'s first-launch rule ([`modal::gate`]).
//! - [`view`]: the modal in the shared overlay frame.
//! - [`fixture`]: an in-memory [`Priming`] (the demo app, the tests, the
//!   screenshots).
//!
//! The app (`claudius-app/src/file_permissions.rs`) runs the gate at
//! launch and opens the modal from Settings → "File permissions (macOS)".

pub mod fixture;
pub mod modal;
pub mod priming;
pub mod view;

pub use fixture::FixturePriming;
pub use modal::{ModalModel, Phase, gate};
pub use priming::{DiskPriming, Priming, ScanResult, Status};
pub use view::{FilePermissionsModal, ModalEvent};
