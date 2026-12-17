//! Pure `codesign` argv builder and entitlements templates for macOS `.app`
//! bundles (U20c).
//!
//! # Signing design
//!
//! - **Entitlements**:
//!   - [`ENTITLEMENTS_NATIVE_PLIST`] (`entitlements.native.plist`): minimal
//!     hardened-runtime entitlement for the native GPUI app
//!     (`com.apple.security.device.audio-input` only, for voice dictation).
//!   - [`ENTITLEMENTS_CLI_PLIST`] (`entitlements.cli.plist`): JIT entitlements
//!     (`com.apple.security.cs.allow-jit`,
//!     `com.apple.security.cs.allow-unsigned-executable-memory`) used only when
//!     re-signing the embedded Claude CLI helper (`Contents/Helpers/claude`).
//! - **Upstream `claude` signature**:
//!   The `@anthropic-ai/claude-agent-sdk-darwin-*` `claude` binary already
//!   ships with a valid, timestamped, hardened-runtime Developer ID signature
//!   from Anthropic (`Developer ID Application: Anthropic PBC (Q6L2SF6YDW)`).
//!   [`ClaudeSigningPolicy::KeepUpstream`] (the default) preserves that
//!   signature untouched; [`ClaudeSigningPolicy::Resign`] re-signs
//!   `Contents/Helpers/claude` with `entitlements.cli.plist` before signing
//!   the outer `.app` bundle.
//! - **Inside-out ordering**:
//!   Nested helpers/binaries are always signed first (deepest path first,
//!   lexicographical tie-breaker), followed by the outer `.app` bundle last.
//!   `--deep` is never passed to signing invocations (only to verification).
//! - **Modes**:
//!   - [`SigningIdentity::AdHoc`] (`-`): local / certless signing without
//!     `--options runtime` or `--timestamp`.
//!   - [`SigningIdentity::DeveloperId`]: release signing (from `--identity`,
//!     `APPLE_DEVELOPER_ID`, or `CSC_NAME`), adding
//!     `--options runtime --timestamp`.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};

use crate::bundle::BundleOutput;

/// Entitlements plist for the native `claudius-app` bundle (audio-input only).
pub const ENTITLEMENTS_NATIVE_PLIST: &str =
    include_str!("../entitlements/entitlements.native.plist");

/// Entitlements plist for re-signing the Claude CLI helper (`allow-jit` +
/// `allow-unsigned-executable-memory`).
pub const ENTITLEMENTS_CLI_PLIST: &str = include_str!("../entitlements/entitlements.cli.plist");

/// Primary environment variable for a Developer ID signing identity.
pub const ENV_APPLE_DEVELOPER_ID: &str = "APPLE_DEVELOPER_ID";

/// Fallback environment variable (matching `electron-builder` convention).
pub const ENV_CSC_NAME: &str = "CSC_NAME";

/// `codesign` executable name used in generated command plans.
pub const CODESIGN_BIN: &str = "codesign";

/// Returns the XML contents of `entitlements.native.plist`.
pub fn entitlements_native_plist() -> &'static str {
    ENTITLEMENTS_NATIVE_PLIST
}

/// Returns the XML contents of `entitlements.cli.plist`.
pub fn entitlements_cli_plist() -> &'static str {
    ENTITLEMENTS_CLI_PLIST
}

/// Which built-in entitlements template to reference or emit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntitlementsKind {
    Native,
    Cli,
}

impl EntitlementsKind {
    pub fn plist_xml(self) -> &'static str {
        match self {
            Self::Native => ENTITLEMENTS_NATIVE_PLIST,
            Self::Cli => ENTITLEMENTS_CLI_PLIST,
        }
    }

    pub fn default_filename(self) -> &'static str {
        match self {
            Self::Native => "entitlements.native.plist",
            Self::Cli => "entitlements.cli.plist",
        }
    }
}

/// Writes both built-in entitlements plists into `dir` and returns
/// `(native_plist_path, cli_plist_path)`.
pub fn write_entitlements_plists(dir: &Path) -> anyhow::Result<(PathBuf, PathBuf)> {
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create entitlements directory {}", dir.display()))?;
    let native = dir.join(EntitlementsKind::Native.default_filename());
    let cli = dir.join(EntitlementsKind::Cli.default_filename());
    fs::write(&native, ENTITLEMENTS_NATIVE_PLIST)
        .with_context(|| format!("failed to write {}", native.display()))?;
    fs::write(&cli, ENTITLEMENTS_CLI_PLIST)
        .with_context(|| format!("failed to write {}", cli.display()))?;
    Ok((native, cli))
}

/// Signing identity mode for `codesign`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SigningIdentity {
    /// Ad-hoc signing (`codesign --sign -`), used for local / certless builds.
    #[default]
    AdHoc,
    /// Developer ID identity (e.g. `"Developer ID Application: Claudius Network (TEAMID)"`).
    /// Adds `--options runtime --timestamp`.
    DeveloperId(String),
}

impl SigningIdentity {
    /// Parses a signing identity string (`"-"` -> [`Self::AdHoc`], any other
    /// non-empty string -> [`Self::DeveloperId`]).
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            bail!("signing identity must not be empty");
        }
        if trimmed == "-" {
            Ok(Self::AdHoc)
        } else {
            Ok(Self::DeveloperId(trimmed.to_owned()))
        }
    }

    /// Resolves the signing identity using an explicit override (e.g. CLI
    /// `--identity`), then `APPLE_DEVELOPER_ID`, then `CSC_NAME`, falling back
    /// to [`Self::AdHoc`].
    pub fn resolve_with_env<F>(explicit: Option<&str>, env_get: F) -> anyhow::Result<Self>
    where
        F: Fn(&str) -> Option<String>,
    {
        if let Some(raw) = explicit {
            return Self::parse(raw);
        }
        for key in [ENV_APPLE_DEVELOPER_ID, ENV_CSC_NAME] {
            if let Some(val) = env_get(key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    return Self::parse(trimmed);
                }
            }
        }
        Ok(Self::AdHoc)
    }

    /// Resolves the signing identity from an explicit override or the process
    /// environment (`APPLE_DEVELOPER_ID`, `CSC_NAME`), defaulting to ad-hoc.
    pub fn from_env(explicit: Option<&str>) -> anyhow::Result<Self> {
        Self::resolve_with_env(explicit, |k| std::env::var(k).ok())
    }

    /// Value passed to `codesign --sign <value>`.
    pub fn as_codesign_arg(&self) -> &str {
        match self {
            Self::AdHoc => "-",
            Self::DeveloperId(id) => id.as_str(),
        }
    }

    pub fn is_adhoc(&self) -> bool {
        matches!(self, Self::AdHoc)
    }

    pub fn is_developer_id(&self) -> bool {
        matches!(self, Self::DeveloperId(_))
    }
}

/// Policy for signing `Contents/Helpers/claude`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClaudeSigningPolicy {
    /// Keep Anthropic's upstream Developer ID + hardened runtime + timestamped
    /// signature on `Contents/Helpers/claude`.
    #[default]
    KeepUpstream,
    /// Re-sign `Contents/Helpers/claude` with `entitlements.cli.plist` before
    /// signing the outer `.app` bundle.
    Resign,
}

/// An additional nested helper binary to sign before the outer `.app` bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperTarget {
    pub path: PathBuf,
    pub entitlements: Option<PathBuf>,
    pub label: String,
}

impl HelperTarget {
    pub fn new(
        path: impl Into<PathBuf>,
        entitlements: Option<PathBuf>,
        label: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            entitlements,
            label: label.into(),
        }
    }
}

/// Pure inputs for building a macOS inside-out signing plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignConfig {
    /// Path to `<Name>.app`.
    pub bundle_dir: PathBuf,
    /// Ad-hoc (`-`) or Developer ID identity.
    pub identity: SigningIdentity,
    /// Path to `entitlements.native.plist` applied to the outer `.app` bundle.
    pub native_entitlements: PathBuf,
    /// Path to `entitlements.cli.plist` applied when re-signing `claude`.
    pub cli_entitlements: Option<PathBuf>,
    /// Whether to preserve Anthropic's signature on `Contents/Helpers/claude`
    /// or re-sign it with `cli_entitlements`.
    pub claude_policy: ClaudeSigningPolicy,
    /// Path to `Contents/Helpers/claude`, if present in the bundle.
    pub claude_helper: Option<PathBuf>,
    /// Additional nested binaries/helpers to sign before the outer `.app`.
    pub extra_helpers: Vec<HelperTarget>,
}

impl SignConfig {
    /// Creates a [`SignConfig`] with [`ClaudeSigningPolicy::KeepUpstream`] and
    /// no helpers registered yet.
    pub fn new(
        bundle_dir: impl Into<PathBuf>,
        identity: SigningIdentity,
        native_entitlements: impl Into<PathBuf>,
    ) -> Self {
        Self {
            bundle_dir: bundle_dir.into(),
            identity,
            native_entitlements: native_entitlements.into(),
            cli_entitlements: None,
            claude_policy: ClaudeSigningPolicy::KeepUpstream,
            claude_helper: None,
            extra_helpers: Vec::new(),
        }
    }

    /// Creates a [`SignConfig`] populated from an assembled [`BundleOutput`].
    pub fn from_bundle_output(
        out: &BundleOutput,
        identity: SigningIdentity,
        native_entitlements: impl Into<PathBuf>,
    ) -> Self {
        let mut cfg = Self::new(&out.bundle_dir, identity, native_entitlements);
        cfg.claude_helper = out.claude_helper.clone();
        cfg
    }

    /// Discovers `Contents/Helpers/claude` (and any other regular files under
    /// `Contents/Helpers/`) from an on-disk `.app` bundle.
    pub fn discover_helpers(&mut self) -> anyhow::Result<()> {
        let helpers_dir = self.bundle_dir.join("Contents/Helpers");
        if !helpers_dir.is_dir() {
            return Ok(());
        }
        let mut entries: Vec<PathBuf> = fs::read_dir(&helpers_dir)
            .with_context(|| format!("failed to read {}", helpers_dir.display()))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        entries.sort();

        for path in entries {
            let is_claude = path.file_name().and_then(|n| n.to_str()) == Some("claude");
            if is_claude {
                if self.claude_helper.is_none() {
                    self.claude_helper = Some(path);
                }
            } else if !self.extra_helpers.iter().any(|h| h.path == path) {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "helper".to_owned());
                self.extra_helpers
                    .push(HelperTarget::new(path, None, format!("helper:{name}")));
            }
        }
        Ok(())
    }
}

/// A single `codesign` command invocation (pure argv representation).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodesignCommand {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub target: PathBuf,
    pub label: String,
}

impl CodesignCommand {
    /// Returns `[program, args...]`.
    pub fn argv(&self) -> Vec<OsString> {
        let mut out = Vec::with_capacity(1 + self.args.len());
        out.push(self.program.clone());
        out.extend(self.args.iter().cloned());
        out
    }

    /// Returns `args` converted lossily to UTF-8 strings (for golden tests /
    /// logging).
    pub fn args_lossy(&self) -> Vec<String> {
        self.args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// Returns `[program, args...]` converted lossily to UTF-8 strings.
    pub fn argv_lossy(&self) -> Vec<String> {
        self.argv()
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// Converts this specification into a runnable [`std::process::Command`].
    pub fn to_command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args);
        cmd
    }

    /// Formats the command as a shell-escaped single line (for `--dry-run`).
    pub fn shell_display(&self) -> String {
        self.argv_lossy()
            .into_iter()
            .map(|tok| shell_quote(&tok))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:=@+".contains(&b))
    {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Ordered inside-out signing plan plus the post-sign verification command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignPlan {
    /// `codesign` commands in inside-out execution order (helpers first,
    /// outer `.app` bundle last).
    pub commands: Vec<CodesignCommand>,
    /// Verification command (`codesign --verify --deep --strict --verbose=2 <bundle>`).
    pub verify_command: CodesignCommand,
}

impl SignPlan {
    /// Returns every signing command's `[program, args...]` as UTF-8 strings.
    pub fn all_argv_lossy(&self) -> Vec<Vec<String>> {
        self.commands
            .iter()
            .map(CodesignCommand::argv_lossy)
            .collect()
    }

    /// Executes each `codesign` command in order, optionally running
    /// `verify_command` afterwards.
    pub fn execute(&self, verify: bool) -> anyhow::Result<()> {
        for cmd in &self.commands {
            run_codesign_command(cmd)?;
        }
        if verify {
            run_codesign_command(&self.verify_command)?;
        }
        Ok(())
    }
}

fn run_codesign_command(cmd: &CodesignCommand) -> anyhow::Result<()> {
    let output = cmd
        .to_command()
        .output()
        .with_context(|| format!("failed to spawn {}", cmd.shell_display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        bail!(
            "codesign step '{}' failed (exit {}):\ncommand: {}\nstdout: {}\nstderr: {}",
            cmd.label,
            output.status,
            cmd.shell_display(),
            stdout.trim(),
            stderr.trim(),
        );
    }
    Ok(())
}

fn build_sign_command(
    identity: &SigningIdentity,
    entitlements: Option<&Path>,
    target: &Path,
    label: impl Into<String>,
) -> CodesignCommand {
    let mut args: Vec<OsString> = vec![
        OsString::from("--force"),
        OsString::from("--sign"),
        OsString::from(identity.as_codesign_arg()),
    ];

    if identity.is_developer_id() {
        args.push(OsString::from("--options"));
        args.push(OsString::from("runtime"));
        args.push(OsString::from("--timestamp"));
    }

    if let Some(ent) = entitlements {
        args.push(OsString::from("--entitlements"));
        args.push(ent.as_os_str().to_os_string());
    }

    args.push(target.as_os_str().to_os_string());

    CodesignCommand {
        program: OsString::from(CODESIGN_BIN),
        args,
        target: target.to_path_buf(),
        label: label.into(),
    }
}

fn build_verify_command(bundle_dir: &Path) -> CodesignCommand {
    CodesignCommand {
        program: OsString::from(CODESIGN_BIN),
        args: vec![
            OsString::from("--verify"),
            OsString::from("--deep"),
            OsString::from("--strict"),
            OsString::from("--verbose=2"),
            bundle_dir.as_os_str().to_os_string(),
        ],
        target: bundle_dir.to_path_buf(),
        label: "verify".to_owned(),
    }
}

/// Builds a deterministic, inside-out [`SignPlan`] from [`SignConfig`] without
/// touching the filesystem or invoking `codesign`.
pub fn build_sign_plan(cfg: &SignConfig) -> anyhow::Result<SignPlan> {
    if cfg.bundle_dir.as_os_str().is_empty() {
        bail!("bundle_dir must not be empty");
    }
    if cfg.native_entitlements.as_os_str().is_empty() {
        bail!("native_entitlements path must not be empty");
    }

    let mut nested: Vec<HelperTarget> = cfg.extra_helpers.clone();

    if cfg.claude_policy == ClaudeSigningPolicy::Resign
        && let Some(claude_path) = &cfg.claude_helper
    {
        let cli_ent = cfg.cli_entitlements.as_ref().ok_or_else(|| {
            anyhow::anyhow!("cli_entitlements path is required when claude_policy is Resign")
        })?;
        if cli_ent.as_os_str().is_empty() {
            bail!("cli_entitlements path must not be empty");
        }
        nested.push(HelperTarget::new(
            claude_path,
            Some(cli_ent.clone()),
            "helper:claude",
        ));
    }

    // Reject duplicate targets and ensure no helper duplicates the outer bundle.
    let mut seen: HashSet<PathBuf> = HashSet::new();
    seen.insert(cfg.bundle_dir.clone());
    for target in &nested {
        if target.path.as_os_str().is_empty() {
            bail!("helper target '{}' has an empty path", target.label);
        }
        if !seen.insert(target.path.clone()) {
            bail!(
                "duplicate signing target in plan: {}",
                target.path.display()
            );
        }
    }

    // Inside-out ordering: deeper paths (more components) first, then
    // lexicographical path order for deterministic argv output.
    nested.sort_by(|a, b| {
        let depth_a = a.path.components().count();
        let depth_b = b.path.components().count();
        depth_b
            .cmp(&depth_a)
            .then_with(|| a.path.as_os_str().cmp(b.path.as_os_str()))
    });

    let mut commands = Vec::with_capacity(nested.len() + 1);
    for helper in &nested {
        commands.push(build_sign_command(
            &cfg.identity,
            helper.entitlements.as_deref(),
            &helper.path,
            helper.label.clone(),
        ));
    }

    // Outer .app bundle is always signed LAST.
    commands.push(build_sign_command(
        &cfg.identity,
        Some(&cfg.native_entitlements),
        &cfg.bundle_dir,
        "app",
    ));

    Ok(SignPlan {
        commands,
        verify_command: build_verify_command(&cfg.bundle_dir),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_parse_handles_adhoc_developer_id_and_empty() {
        assert_eq!(SigningIdentity::parse("-").unwrap(), SigningIdentity::AdHoc);
        assert_eq!(
            SigningIdentity::parse("  -  ").unwrap(),
            SigningIdentity::AdHoc
        );
        assert_eq!(
            SigningIdentity::parse("Developer ID Application: Claudius Network (TEAM1234)")
                .unwrap(),
            SigningIdentity::DeveloperId(
                "Developer ID Application: Claudius Network (TEAM1234)".to_owned()
            )
        );
        assert!(SigningIdentity::parse("").is_err());
        assert!(SigningIdentity::parse("   ").is_err());
    }

    #[test]
    fn identity_resolve_precedence_explicit_then_apple_dev_id_then_csc_name_then_adhoc() {
        // Explicit wins over env
        let id = SigningIdentity::resolve_with_env(Some("-"), |k| match k {
            ENV_APPLE_DEVELOPER_ID => Some("Developer ID Application: Env".to_owned()),
            _ => None,
        })
        .unwrap();
        assert_eq!(id, SigningIdentity::AdHoc);

        // APPLE_DEVELOPER_ID wins over CSC_NAME
        let id = SigningIdentity::resolve_with_env(None, |k| match k {
            ENV_APPLE_DEVELOPER_ID => Some("Developer ID Application: Primary".to_owned()),
            ENV_CSC_NAME => Some("Developer ID Application: Fallback".to_owned()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            id,
            SigningIdentity::DeveloperId("Developer ID Application: Primary".to_owned())
        );

        // CSC_NAME used when APPLE_DEVELOPER_ID is unset or blank
        let id = SigningIdentity::resolve_with_env(None, |k| match k {
            ENV_APPLE_DEVELOPER_ID => Some("   ".to_owned()),
            ENV_CSC_NAME => Some("Developer ID Application: Fallback".to_owned()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            id,
            SigningIdentity::DeveloperId("Developer ID Application: Fallback".to_owned())
        );

        // Defaults to AdHoc when nothing is set
        let id = SigningIdentity::resolve_with_env(None, |_| None).unwrap();
        assert_eq!(id, SigningIdentity::AdHoc);
    }

    #[test]
    fn shell_quote_handles_spaces_and_single_quotes() {
        assert_eq!(shell_quote("--force"), "--force");
        assert_eq!(
            shell_quote("/tmp/Claudius Native.app"),
            "'/tmp/Claudius Native.app'"
        );
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }
}
