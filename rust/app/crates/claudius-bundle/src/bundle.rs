//! Directory layout, file copying, permissions, and validation for macOS `.app`
//! bundle assembly.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};

use crate::plist::{
    DEFAULT_APP_NAME, DEFAULT_BUNDLE_ID, DEFAULT_CATEGORY, DEFAULT_COPYRIGHT,
    DEFAULT_MIN_SYSTEM_VERSION, DEFAULT_URL_SCHEME, PKG_INFO, PlistConfig, USAGE_DESCRIPTIONS,
    bundle_version, render_info_plist,
};

/// Inputs for assembling `<app_name>.app` under `out_dir`.
#[derive(Clone, Debug)]
pub struct BundleConfig {
    /// Output parent directory where `<app_name>.app` is created.
    pub out_dir: PathBuf,
    /// Display name and `.app` bundle stem (e.g. `"Claudius Native"` ->
    /// `Claudius Native.app`).
    pub app_name: String,
    /// Filename under `Contents/MacOS/` and `CFBundleExecutable`. Defaults to
    /// `app_name` when `None`.
    pub executable_name: Option<String>,
    /// `CFBundleIdentifier` (e.g. `"network.claudius.native"`).
    pub bundle_id: String,
    /// `CFBundleShortVersionString` (e.g. `"0.3.327"`).
    pub version: String,
    /// Optional release counter appended to `version` for `CFBundleVersion`
    /// (e.g. `Some("4")` -> `"0.3.327.4"`).
    pub release_counter: Option<String>,
    /// Built `claudius-app` binary to copy into `Contents/MacOS/`.
    pub app_bin: PathBuf,
    /// Optional SDK `claude` helper binary to copy into `Contents/Helpers/claude`.
    pub claude_bin: Option<PathBuf>,
    /// Optional `.icns` icon file to copy into `Contents/Resources/`.
    pub icon: Option<PathBuf>,
    /// License / third-party notice files to copy into `Contents/Resources/`.
    pub licenses: Vec<PathBuf>,
    /// Any additional resource files to copy into `Contents/Resources/`.
    pub extra_resources: Vec<PathBuf>,
    /// `LSApplicationCategoryType`.
    pub category: String,
    /// `LSMinimumSystemVersion`.
    pub min_system_version: String,
    /// `NSHumanReadableCopyright`.
    pub copyright: String,
    /// URL schemes registered under `CFBundleURLTypes`.
    pub url_schemes: Vec<String>,
    /// Whether to remove an existing `<out_dir>/<app_name>.app` before
    /// assembling.
    pub overwrite: bool,
}

impl BundleConfig {
    /// Creates a [`BundleConfig`] with Claudius defaults for name, bundle id,
    /// category, minimum macOS version, copyright, and `claudius://` scheme.
    pub fn new(
        out_dir: impl Into<PathBuf>,
        app_bin: impl Into<PathBuf>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            out_dir: out_dir.into(),
            app_name: DEFAULT_APP_NAME.to_owned(),
            executable_name: None,
            bundle_id: DEFAULT_BUNDLE_ID.to_owned(),
            version: version.into(),
            release_counter: None,
            app_bin: app_bin.into(),
            claude_bin: None,
            icon: None,
            licenses: Vec::new(),
            extra_resources: Vec::new(),
            category: DEFAULT_CATEGORY.to_owned(),
            min_system_version: DEFAULT_MIN_SYSTEM_VERSION.to_owned(),
            copyright: DEFAULT_COPYRIGHT.to_owned(),
            url_schemes: vec![DEFAULT_URL_SCHEME.to_owned()],
            overwrite: false,
        }
    }

    /// Effective executable filename inside `Contents/MacOS/`.
    pub fn effective_executable_name(&self) -> &str {
        self.executable_name.as_deref().unwrap_or(&self.app_name)
    }

    /// Builds the [`PlistConfig`] corresponding to this bundle configuration.
    pub fn plist_config(&self) -> anyhow::Result<PlistConfig> {
        let icon_file = match &self.icon {
            Some(path) => Some(file_name_str(path, "icon")?),
            None => None,
        };
        let mut cfg = PlistConfig::with_defaults(
            &self.app_name,
            self.effective_executable_name(),
            &self.bundle_id,
            &self.version,
            bundle_version(&self.version, self.release_counter.as_deref()),
        );
        cfg.icon_file = icon_file;
        cfg.category = self.category.clone();
        cfg.min_system_version = self.min_system_version.clone();
        cfg.copyright = self.copyright.clone();
        cfg.url_schemes = self.url_schemes.clone();
        cfg.usage_descriptions = USAGE_DESCRIPTIONS
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Ok(cfg)
    }
}

/// Paths written by [`assemble`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleOutput {
    pub bundle_dir: PathBuf,
    pub info_plist: PathBuf,
    pub pkg_info: PathBuf,
    pub executable: PathBuf,
    pub claude_helper: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    pub resources: Vec<PathBuf>,
}

fn validate_single_name(name: &str, label: &str) -> anyhow::Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        bail!("{label} must not be empty");
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        bail!("{label} ({name:?}) must be a single path component without separators");
    }
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => bail!("{label} ({name:?}) must be a normal single path component"),
    }
}

fn ensure_regular_file(path: &Path, label: &str) -> anyhow::Result<()> {
    let meta =
        fs::metadata(path).with_context(|| format!("missing {label} at {}", path.display()))?;
    if !meta.is_file() {
        bail!("{label} at {} is not a regular file", path.display());
    }
    Ok(())
}

fn file_name_str(path: &Path, label: &str) -> anyhow::Result<String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{label} path {} has no valid UTF-8 filename",
                path.display()
            )
        })
}

fn copy_file_with_mode(src: &Path, dst: &Path, mode: u32) -> anyhow::Result<()> {
    fs::copy(src, dst)
        .with_context(|| format!("failed to copy {} to {}", src.display(), dst.display()))?;
    set_mode(dst, mode)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .with_context(|| format!("failed to chmod {:o} on {}", mode, path.display()))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> anyhow::Result<()> {
    Ok(())
}

/// Validates inputs and assembles `<out_dir>/<app_name>.app`.
pub fn assemble(cfg: &BundleConfig) -> anyhow::Result<BundleOutput> {
    validate_single_name(&cfg.app_name, "app_name")?;
    let exe_name = cfg.effective_executable_name();
    validate_single_name(exe_name, "executable_name")?;

    let plist_cfg = cfg.plist_config()?;
    plist_cfg.validate()?;

    ensure_regular_file(&cfg.app_bin, "app binary")?;
    if let Some(claude) = &cfg.claude_bin {
        ensure_regular_file(claude, "claude helper binary")?;
    }
    if let Some(icon) = &cfg.icon {
        ensure_regular_file(icon, "icon file")?;
    }

    let mut seen_resources = HashSet::new();
    if let Some(icon_name) = &plist_cfg.icon_file {
        seen_resources.insert(icon_name.clone());
    }
    for lic in &cfg.licenses {
        ensure_regular_file(lic, "license file")?;
        let name = file_name_str(lic, "license file")?;
        if !seen_resources.insert(name.clone()) {
            bail!("duplicate resource filename in Contents/Resources: {name}");
        }
    }
    for res in &cfg.extra_resources {
        ensure_regular_file(res, "resource file")?;
        let name = file_name_str(res, "resource file")?;
        if !seen_resources.insert(name.clone()) {
            bail!("duplicate resource filename in Contents/Resources: {name}");
        }
    }

    let bundle_dir = cfg.out_dir.join(format!("{}.app", cfg.app_name));
    if bundle_dir.exists() {
        if cfg.overwrite {
            fs::remove_dir_all(&bundle_dir).with_context(|| {
                format!(
                    "failed to remove existing bundle at {}",
                    bundle_dir.display()
                )
            })?;
        } else {
            bail!(
                "bundle already exists at {} (pass --overwrite to replace)",
                bundle_dir.display()
            );
        }
    }

    let contents = bundle_dir.join("Contents");
    let macos_dir = contents.join("MacOS");
    let resources_dir = contents.join("Resources");

    fs::create_dir_all(&macos_dir)
        .with_context(|| format!("failed to create {}", macos_dir.display()))?;
    fs::create_dir_all(&resources_dir)
        .with_context(|| format!("failed to create {}", resources_dir.display()))?;

    // Main executable (0o755)
    let executable = macos_dir.join(exe_name);
    copy_file_with_mode(&cfg.app_bin, &executable, 0o755)?;

    // Optional SDK claude helper (0o755)
    let claude_helper = if let Some(src) = &cfg.claude_bin {
        let helpers_dir = contents.join("Helpers");
        fs::create_dir_all(&helpers_dir)
            .with_context(|| format!("failed to create {}", helpers_dir.display()))?;
        let dst = helpers_dir.join("claude");
        copy_file_with_mode(src, &dst, 0o755)?;
        Some(dst)
    } else {
        None
    };

    // Optional icon
    let icon = if let Some(src) = &cfg.icon {
        let name = file_name_str(src, "icon")?;
        let dst = resources_dir.join(name);
        copy_file_with_mode(src, &dst, 0o644)?;
        Some(dst)
    } else {
        None
    };

    // Licenses & extra resources
    let mut resources = Vec::with_capacity(cfg.licenses.len() + cfg.extra_resources.len());
    for src in cfg.licenses.iter().chain(cfg.extra_resources.iter()) {
        let name = file_name_str(src, "resource")?;
        let dst = resources_dir.join(name);
        copy_file_with_mode(src, &dst, 0o644)?;
        resources.push(dst);
    }

    // Info.plist
    let info_plist = contents.join("Info.plist");
    let plist_xml = render_info_plist(&plist_cfg);
    fs::write(&info_plist, plist_xml.as_bytes())
        .with_context(|| format!("failed to write {}", info_plist.display()))?;
    set_mode(&info_plist, 0o644)?;

    // PkgInfo
    let pkg_info = contents.join("PkgInfo");
    fs::write(&pkg_info, PKG_INFO)
        .with_context(|| format!("failed to write {}", pkg_info.display()))?;
    set_mode(&pkg_info, 0o644)?;

    Ok(BundleOutput {
        bundle_dir,
        info_plist,
        pkg_info,
        executable,
        claude_helper,
        icon,
        resources,
    })
}
