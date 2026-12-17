//! `claudius-bundle`: macOS `.app` bundle assembler for the native Claudius
//! app (U20b).
//!
//! Assembles `<Name>.app/Contents/{MacOS,Helpers,Resources,Info.plist,PkgInfo}`
//! from a built `claudius-app` binary, the target-arch SDK `claude` helper,
//! `icon.icns`, license / notice files, and any extra resources.

pub mod bundle;
pub mod cli;
pub mod plist;
pub mod sign;

pub use bundle::{BundleConfig, BundleOutput, assemble};
pub use plist::{
    DEFAULT_APP_NAME, DEFAULT_BUNDLE_ID, DEFAULT_CATEGORY, DEFAULT_COPYRIGHT,
    DEFAULT_MIN_SYSTEM_VERSION, DEFAULT_URL_SCHEME, PKG_INFO, PackageMetadata, PlistConfig,
    USAGE_DESCRIPTIONS, bundle_version, read_package_metadata, render_info_plist,
};
pub use sign::{
    CODESIGN_BIN, ClaudeSigningPolicy, CodesignCommand, ENTITLEMENTS_CLI_PLIST,
    ENTITLEMENTS_NATIVE_PLIST, ENV_APPLE_DEVELOPER_ID, ENV_CSC_NAME, EntitlementsKind,
    HelperTarget, SignConfig, SignPlan, SigningIdentity, build_sign_plan, entitlements_cli_plist,
    entitlements_native_plist, write_entitlements_plists,
};
