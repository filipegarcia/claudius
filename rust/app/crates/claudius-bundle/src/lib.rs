//! `claudius-bundle`: macOS `.app` bundle assembler for the native Claudius
//! app (U20b).
//!
//! Assembles `<Name>.app/Contents/{MacOS,Helpers,Resources,Info.plist,PkgInfo}`
//! from a built `claudius-app` binary, the target-arch SDK `claude` helper,
//! `icon.icns`, license / notice files, and any extra resources.

pub mod bundle;
pub mod cli;
pub mod plist;

pub use bundle::{BundleConfig, BundleOutput, assemble};
pub use plist::{
    DEFAULT_APP_NAME, DEFAULT_BUNDLE_ID, DEFAULT_CATEGORY, DEFAULT_COPYRIGHT,
    DEFAULT_MIN_SYSTEM_VERSION, DEFAULT_URL_SCHEME, PKG_INFO, PackageMetadata, PlistConfig,
    USAGE_DESCRIPTIONS, bundle_version, read_package_metadata, render_info_plist,
};
