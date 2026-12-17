//! `Info.plist` and `PkgInfo` generation for macOS `.app` bundles.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::{Context, bail};

/// Default bundle display / product name (per U19a transition identity).
pub const DEFAULT_APP_NAME: &str = "Claudius Native";

/// Default macOS `CFBundleIdentifier` (per U19a transition identity).
pub const DEFAULT_BUNDLE_ID: &str = "network.claudius.native";

/// Default `LSApplicationCategoryType` (matches `electron-builder.yml` `mac.category`).
pub const DEFAULT_CATEGORY: &str = "public.app-category.developer-tools";

/// Minimum macOS version supported by GPUI's Metal renderer.
pub const DEFAULT_MIN_SYSTEM_VERSION: &str = "12.0";

/// Default `NSHumanReadableCopyright` (matches `electron-builder.yml` + `package.json`).
pub const DEFAULT_COPYRIGHT: &str = "Copyright (c) Claudius Network";

/// Default deep-link URL scheme (`claudius://`, per U18b).
pub const DEFAULT_URL_SCHEME: &str = "claudius";

/// Standard macOS application `Contents/PkgInfo` bytes (8 bytes, no newline).
pub const PKG_INFO: &[u8] = b"APPL????";

/// The 9 macOS TCC / usage description strings from `electron-builder.yml`
/// `mac.extendInfo`. Kept in sync by the `electron-builder.yml` drift test.
pub const USAGE_DESCRIPTIONS: &[(&str, &str)] = &[
    (
        "NSDesktopFolderUsageDescription",
        "Claudius needs access to your Desktop folder only when you pick a project from there. Files stay on your machine.",
    ),
    (
        "NSDocumentsFolderUsageDescription",
        "Claudius needs access to your Documents folder only when you pick a project from there. Files stay on your machine.",
    ),
    (
        "NSDownloadsFolderUsageDescription",
        "Claudius needs access to your Downloads folder only when you pick a project from there. Files stay on your machine.",
    ),
    (
        "NSPicturesFolderUsageDescription",
        "Claudius needs access to your Pictures folder only when you pick a project from there. Files stay on your machine.",
    ),
    (
        "NSMusicFolderUsageDescription",
        "Claudius needs access to your Music folder only when you pick a project from there. Files stay on your machine.",
    ),
    (
        "NSMoviesFolderUsageDescription",
        "Claudius needs access to your Movies folder only when you pick a project from there. Files stay on your machine.",
    ),
    (
        "NSRemovableVolumesUsageDescription",
        "Claudius needs access to removable volumes only when you pick a project from one. Files stay on your machine.",
    ),
    (
        "NSNetworkVolumesUsageDescription",
        "Claudius needs access to network volumes only when you pick a project from one. Files stay on your machine.",
    ),
    (
        "NSMicrophoneUsageDescription",
        "Claudius captures audio from your microphone only while voice dictation is active (when you click the mic button in the composer). Audio is streamed to Anthropic for live transcription and is not stored on your machine.",
    ),
];

/// Metadata extracted from `package.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageMetadata {
    pub version: String,
    pub author: Option<String>,
}

/// Reads `version` (required) and `author` (optional string) from a
/// `package.json` file.
pub fn read_package_metadata(path: &Path) -> anyhow::Result<PackageMetadata> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read package.json at {}", path.display()))?;
    let val: serde_json::Value = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse package.json at {}", path.display()))?;
    let version = val
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "package.json at {} has no non-empty string \"version\"",
                path.display()
            )
        })?
        .to_owned();
    let author = val
        .get("author")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Ok(PackageMetadata { version, author })
}

/// Formats `CFBundleVersion` from a semver `version` and optional release
/// counter (`"0.3.327"` + `Some("4")` -> `"0.3.327.4"`).
pub fn bundle_version(version: &str, release_counter: Option<&str>) -> String {
    match release_counter.map(str::trim).filter(|s| !s.is_empty()) {
        Some(counter) => format!("{version}.{counter}"),
        None => version.to_owned(),
    }
}

/// All fields needed to render `Contents/Info.plist`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlistConfig {
    pub app_name: String,
    pub executable_name: String,
    pub bundle_id: String,
    pub short_version: String,
    pub bundle_version: String,
    pub icon_file: Option<String>,
    pub category: String,
    pub min_system_version: String,
    pub copyright: String,
    pub url_schemes: Vec<String>,
    pub usage_descriptions: Vec<(String, String)>,
}

impl PlistConfig {
    /// Builds a [`PlistConfig`] with Claudius's defaults for category, minimum
    /// macOS version, copyright, `claudius://` URL scheme, and all 9 TCC usage
    /// strings.
    pub fn with_defaults(
        app_name: impl Into<String>,
        executable_name: impl Into<String>,
        bundle_id: impl Into<String>,
        short_version: impl Into<String>,
        bundle_version: impl Into<String>,
    ) -> Self {
        Self {
            app_name: app_name.into(),
            executable_name: executable_name.into(),
            bundle_id: bundle_id.into(),
            short_version: short_version.into(),
            bundle_version: bundle_version.into(),
            icon_file: None,
            category: DEFAULT_CATEGORY.to_owned(),
            min_system_version: DEFAULT_MIN_SYSTEM_VERSION.to_owned(),
            copyright: DEFAULT_COPYRIGHT.to_owned(),
            url_schemes: vec![DEFAULT_URL_SCHEME.to_owned()],
            usage_descriptions: USAGE_DESCRIPTIONS
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if self.app_name.trim().is_empty() {
            bail!("CFBundleName / app_name must not be empty");
        }
        if self.executable_name.trim().is_empty() {
            bail!("CFBundleExecutable / executable_name must not be empty");
        }
        if self.bundle_id.trim().is_empty() {
            bail!("CFBundleIdentifier / bundle_id must not be empty");
        }
        if self.short_version.trim().is_empty() {
            bail!("CFBundleShortVersionString / short_version must not be empty");
        }
        if self.bundle_version.trim().is_empty() {
            bail!("CFBundleVersion / bundle_version must not be empty");
        }
        Ok(())
    }
}

/// Escapes XML special characters for text nodes in a plist.
pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn push_string_entry(out: &mut String, indent: &str, key: &str, value: &str) {
    let _ = writeln!(out, "{indent}<key>{}</key>", xml_escape(key));
    let _ = writeln!(out, "{indent}<string>{}</string>", xml_escape(value));
}

fn push_bool_entry(out: &mut String, indent: &str, key: &str, value: bool) {
    let _ = writeln!(out, "{indent}<key>{}</key>", xml_escape(key));
    let tag = if value { "<true/>" } else { "<false/>" };
    let _ = writeln!(out, "{indent}{tag}");
}

/// Renders an Apple XML Property List 1.0 document for `Contents/Info.plist`.
pub fn render_info_plist(cfg: &PlistConfig) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
    out.push_str("<plist version=\"1.0\">\n");
    out.push_str("<dict>\n");

    let ind = "    ";
    push_string_entry(&mut out, ind, "CFBundleDevelopmentRegion", "en");
    push_string_entry(&mut out, ind, "CFBundleDisplayName", &cfg.app_name);
    push_string_entry(&mut out, ind, "CFBundleExecutable", &cfg.executable_name);
    if let Some(icon) = cfg.icon_file.as_deref().filter(|s| !s.is_empty()) {
        push_string_entry(&mut out, ind, "CFBundleIconFile", icon);
    }
    push_string_entry(&mut out, ind, "CFBundleIdentifier", &cfg.bundle_id);
    push_string_entry(&mut out, ind, "CFBundleInfoDictionaryVersion", "6.0");
    push_string_entry(&mut out, ind, "CFBundleName", &cfg.app_name);
    push_string_entry(&mut out, ind, "CFBundlePackageType", "APPL");
    push_string_entry(
        &mut out,
        ind,
        "CFBundleShortVersionString",
        &cfg.short_version,
    );

    if !cfg.url_schemes.is_empty() {
        out.push_str("    <key>CFBundleURLTypes</key>\n");
        out.push_str("    <array>\n");
        out.push_str("        <dict>\n");
        push_string_entry(&mut out, "            ", "CFBundleTypeRole", "Viewer");
        push_string_entry(&mut out, "            ", "CFBundleURLName", &cfg.bundle_id);
        out.push_str("            <key>CFBundleURLSchemes</key>\n");
        out.push_str("            <array>\n");
        for scheme in &cfg.url_schemes {
            let _ = writeln!(
                out,
                "                <string>{}</string>",
                xml_escape(scheme)
            );
        }
        out.push_str("            </array>\n");
        out.push_str("        </dict>\n");
        out.push_str("    </array>\n");
    }

    push_string_entry(&mut out, ind, "CFBundleVersion", &cfg.bundle_version);
    push_string_entry(&mut out, ind, "LSApplicationCategoryType", &cfg.category);
    push_string_entry(
        &mut out,
        ind,
        "LSMinimumSystemVersion",
        &cfg.min_system_version,
    );
    push_bool_entry(&mut out, ind, "NSHighResolutionCapable", true);
    push_string_entry(&mut out, ind, "NSHumanReadableCopyright", &cfg.copyright);
    push_bool_entry(&mut out, ind, "NSRequiresAquaSystemAppearance", false);
    push_bool_entry(&mut out, ind, "NSSupportsAutomaticGraphicsSwitching", true);

    for (key, value) in &cfg.usage_descriptions {
        push_string_entry(&mut out, ind, key, value);
    }

    out.push_str("</dict>\n");
    out.push_str("</plist>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_handles_all_five_entities() {
        assert_eq!(
            xml_escape("A & B < C > \"D\" 'E'"),
            "A &amp; B &lt; C &gt; &quot;D&quot; &apos;E&apos;"
        );
    }

    #[test]
    fn bundle_version_appends_counter_only_when_non_empty() {
        assert_eq!(bundle_version("0.3.327", None), "0.3.327");
        assert_eq!(bundle_version("0.3.327", Some("")), "0.3.327");
        assert_eq!(bundle_version("0.3.327", Some("   ")), "0.3.327");
        assert_eq!(bundle_version("0.3.327", Some("4")), "0.3.327.4");
        assert_eq!(bundle_version("0.3.327", Some(" 12 ")), "0.3.327.12");
    }

    #[test]
    fn render_escapes_special_characters_in_values() {
        let mut cfg = PlistConfig::with_defaults(
            "Claudius <Dev> & Friends",
            "Claudius",
            "network.claudius.native",
            "0.3.327",
            "0.3.327.1",
        );
        cfg.copyright = "Copyright (c) A & B \"Co\"".to_owned();
        let xml = render_info_plist(&cfg);
        assert!(xml.contains("<string>Claudius &lt;Dev&gt; &amp; Friends</string>"));
        assert!(xml.contains("<string>Copyright (c) A &amp; B &quot;Co&quot;</string>"));
    }

    #[test]
    fn validate_rejects_empty_required_fields() {
        let base = PlistConfig::with_defaults("App", "App", "net.example.app", "1.0.0", "1.0.0.0");
        assert!(base.validate().is_ok());

        let mut bad = base.clone();
        bad.app_name = " ".into();
        assert!(bad.validate().is_err());

        let mut bad = base.clone();
        bad.executable_name = "".into();
        assert!(bad.validate().is_err());

        let mut bad = base.clone();
        bad.bundle_id = "".into();
        assert!(bad.validate().is_err());

        let mut bad = base.clone();
        bad.short_version = "".into();
        assert!(bad.validate().is_err());

        let mut bad = base.clone();
        bad.bundle_version = "".into();
        assert!(bad.validate().is_err());
    }
}
