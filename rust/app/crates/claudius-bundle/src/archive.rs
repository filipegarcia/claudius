//! Pure `ditto` archive command builder and execution helper for macOS `.app`
//! bundles (U20d).
//!
//! Produces `Claudius-Native-<ver>-mac-<arch>.zip` via:
//!
//! ```text
//! ditto -c -k --keepParent <BUNDLE.app> <OUT_DIR>/Claudius-Native-<ver>-mac-<arch>.zip
//! ```
//!
//! `ditto` (not `zip`) is required on macOS because it preserves Mach-O
//! permissions, symlinks, extended attributes, and code signatures cleanly,
//! matching how `claudius-self-update` extracts the zip on the client side.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, bail};

/// `ditto` executable name used in generated archive commands.
pub const DITTO_BIN: &str = "ditto";

/// Default archive filename prefix for the native macOS bundle.
pub const DEFAULT_ARCHIVE_PREFIX: &str = "Claudius-Native";

/// macOS target architecture for native release archives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MacArch {
    Arm64,
    X64,
}

impl MacArch {
    /// Parses a Node/electron-builder (`arm64`, `x64`) or Rust (`aarch64`,
    /// `x86_64`) architecture name.
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "arm64" | "aarch64" => Ok(Self::Arm64),
            "x64" | "x86_64" | "amd64" => Ok(Self::X64),
            other => bail!("unsupported macOS arch {other:?} (expected arm64 or x64)"),
        }
    }

    /// Detects the host architecture when running on arm64 or x86_64.
    pub fn host() -> anyhow::Result<Self> {
        Self::parse(std::env::consts::ARCH)
    }

    /// Canonical arch token used in release filenames and update manifests
    /// (`"arm64"` or `"x64"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Arm64 => "arm64",
            Self::X64 => "x64",
        }
    }
}

impl fmt::Display for MacArch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn validate_filename_token(value: &str, label: &str) -> anyhow::Result<()> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        bail!("{label} must not be empty");
    }
    if trimmed != value {
        bail!("{label} ({value:?}) must not have leading or trailing whitespace");
    }
    if value.contains('/') || value.contains('\\') || value.contains('\0') {
        bail!("{label} ({value:?}) must not contain path separators");
    }
    Ok(())
}

/// Builds the release archive filename: `<prefix>-<version>-mac-<arch>.zip`
/// (e.g. `Claudius-Native-0.3.330-mac-arm64.zip`).
pub fn archive_filename(prefix: &str, version: &str, arch: MacArch) -> anyhow::Result<String> {
    validate_filename_token(prefix, "archive prefix")?;
    validate_filename_token(version, "version")?;
    Ok(format!("{prefix}-{version}-mac-{}.zip", arch.as_str()))
}

/// Pure inputs for building a `ditto -c -k --keepParent` archive command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveConfig {
    /// Path to `<Name>.app`.
    pub bundle_dir: PathBuf,
    /// Directory where the `.zip` archive will be written.
    pub out_dir: PathBuf,
    /// Release version string (e.g. `"0.3.330"`).
    pub version: String,
    /// Target macOS architecture (`arm64` or `x64`).
    pub arch: MacArch,
    /// Filename prefix (defaults to [`DEFAULT_ARCHIVE_PREFIX`], `"Claudius-Native"`).
    pub prefix: String,
    /// Whether to replace an existing archive at the target path.
    pub overwrite: bool,
}

impl ArchiveConfig {
    /// Creates an [`ArchiveConfig`] with [`DEFAULT_ARCHIVE_PREFIX`] and
    /// `overwrite = false`.
    pub fn new(
        bundle_dir: impl Into<PathBuf>,
        out_dir: impl Into<PathBuf>,
        version: impl Into<String>,
        arch: MacArch,
    ) -> Self {
        Self {
            bundle_dir: bundle_dir.into(),
            out_dir: out_dir.into(),
            version: version.into(),
            arch,
            prefix: DEFAULT_ARCHIVE_PREFIX.to_owned(),
            overwrite: false,
        }
    }

    /// Computes `<prefix>-<version>-mac-<arch>.zip`.
    pub fn archive_filename(&self) -> anyhow::Result<String> {
        archive_filename(&self.prefix, &self.version, self.arch)
    }

    /// Computes `<out_dir>/<prefix>-<version>-mac-<arch>.zip`.
    pub fn archive_path(&self) -> anyhow::Result<PathBuf> {
        Ok(self.out_dir.join(self.archive_filename()?))
    }
}

/// A pure `ditto` command invocation (`ditto -c -k --keepParent <app> <zip>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DittoCommand {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub bundle_dir: PathBuf,
    pub archive_path: PathBuf,
}

impl DittoCommand {
    /// Returns `[program, args...]`.
    pub fn argv(&self) -> Vec<OsString> {
        let mut out = Vec::with_capacity(1 + self.args.len());
        out.push(self.program.clone());
        out.extend(self.args.iter().cloned());
        out
    }

    /// Returns `args` converted lossily to UTF-8 strings.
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

    /// Executes `ditto` to create [`Self::archive_path`] from [`Self::bundle_dir`].
    pub fn execute(&self, overwrite: bool) -> anyhow::Result<PathBuf> {
        if !self.bundle_dir.is_dir() {
            bail!(
                "bundle directory does not exist: {}",
                self.bundle_dir.display()
            );
        }
        if let Some(parent) = self
            .archive_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).with_context(|| {
                format!("failed to create output directory {}", parent.display())
            })?;
        }
        if self.archive_path.exists() {
            if overwrite {
                fs::remove_file(&self.archive_path).with_context(|| {
                    format!(
                        "failed to remove existing archive {}",
                        self.archive_path.display()
                    )
                })?;
            } else {
                bail!(
                    "archive already exists at {} (pass --overwrite to replace)",
                    self.archive_path.display()
                );
            }
        }

        let output = self
            .to_command()
            .output()
            .with_context(|| format!("failed to spawn {}", self.shell_display()))?;
        if !output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!(
                "ditto failed (exit {}):\ncommand: {}\nstdout: {}\nstderr: {}",
                output.status,
                self.shell_display(),
                stdout.trim(),
                stderr.trim(),
            );
        }

        Ok(self.archive_path.clone())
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

/// Builds a pure `ditto -c -k --keepParent <bundle> <out>/Claudius-Native-<ver>-mac-<arch>.zip`
/// command without touching the filesystem or invoking `ditto`.
pub fn build_ditto_command(cfg: &ArchiveConfig) -> anyhow::Result<DittoCommand> {
    if cfg.bundle_dir.as_os_str().is_empty() {
        bail!("bundle_dir must not be empty");
    }
    if cfg.out_dir.as_os_str().is_empty() {
        bail!("out_dir must not be empty");
    }
    let archive_path = cfg.archive_path()?;
    build_ditto_command_to_path(&cfg.bundle_dir, &archive_path)
}

/// Builds a pure `ditto -c -k --keepParent <bundle> <archive_path>` command for
/// an explicit destination path.
pub fn build_ditto_command_to_path(
    bundle_dir: &Path,
    archive_path: &Path,
) -> anyhow::Result<DittoCommand> {
    if bundle_dir.as_os_str().is_empty() {
        bail!("bundle_dir must not be empty");
    }
    if archive_path.as_os_str().is_empty() {
        bail!("archive_path must not be empty");
    }
    Ok(DittoCommand {
        program: OsString::from(DITTO_BIN),
        args: vec![
            OsString::from("-c"),
            OsString::from("-k"),
            OsString::from("--keepParent"),
            bundle_dir.as_os_str().to_os_string(),
            archive_path.as_os_str().to_os_string(),
        ],
        bundle_dir: bundle_dir.to_path_buf(),
        archive_path: archive_path.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_arch_parses_node_and_rust_names() {
        assert_eq!(MacArch::parse("arm64").unwrap(), MacArch::Arm64);
        assert_eq!(MacArch::parse("aarch64").unwrap(), MacArch::Arm64);
        assert_eq!(MacArch::parse("ARM64").unwrap(), MacArch::Arm64);
        assert_eq!(MacArch::parse("x64").unwrap(), MacArch::X64);
        assert_eq!(MacArch::parse("x86_64").unwrap(), MacArch::X64);
        assert_eq!(MacArch::parse("amd64").unwrap(), MacArch::X64);
        assert!(MacArch::parse("ia32").is_err());
        assert!(MacArch::parse("").is_err());
    }

    #[test]
    fn archive_filename_matches_native_convention() {
        assert_eq!(
            archive_filename(DEFAULT_ARCHIVE_PREFIX, "0.3.330", MacArch::Arm64).unwrap(),
            "Claudius-Native-0.3.330-mac-arm64.zip"
        );
        assert_eq!(
            archive_filename(DEFAULT_ARCHIVE_PREFIX, "0.3.330", MacArch::X64).unwrap(),
            "Claudius-Native-0.3.330-mac-x64.zip"
        );
        assert!(archive_filename("", "0.3.330", MacArch::Arm64).is_err());
        assert!(archive_filename("Claudius/Native", "0.3.330", MacArch::Arm64).is_err());
        assert!(archive_filename(DEFAULT_ARCHIVE_PREFIX, "", MacArch::Arm64).is_err());
        assert!(archive_filename(DEFAULT_ARCHIVE_PREFIX, "0.3/1", MacArch::Arm64).is_err());
    }

    #[cfg_attr(windows, ignore = "macOS tool arguments, with Unix paths")]
    #[test]
    fn build_ditto_command_emits_expected_argv() {
        let cfg = ArchiveConfig::new(
            "/dist/Claudius Native.app",
            "/dist/release",
            "0.3.330",
            MacArch::Arm64,
        );
        let cmd = build_ditto_command(&cfg).unwrap();
        assert_eq!(
            cmd.argv_lossy(),
            vec![
                "ditto",
                "-c",
                "-k",
                "--keepParent",
                "/dist/Claudius Native.app",
                "/dist/release/Claudius-Native-0.3.330-mac-arm64.zip",
            ]
        );
        assert_eq!(
            cmd.shell_display(),
            "ditto -c -k --keepParent '/dist/Claudius Native.app' /dist/release/Claudius-Native-0.3.330-mac-arm64.zip"
        );
    }

    #[test]
    fn build_ditto_command_rejects_empty_paths() {
        let cfg = ArchiveConfig::new("", "/dist", "0.3.330", MacArch::X64);
        assert!(build_ditto_command(&cfg).is_err());

        let cfg = ArchiveConfig::new("/dist/Claudius Native.app", "", "0.3.330", MacArch::X64);
        assert!(build_ditto_command(&cfg).is_err());
    }
}
