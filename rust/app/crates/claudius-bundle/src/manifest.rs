//! Single-arch update manifest writer in electron-builder's `latest-mac.yml`
//! shape (U20d).
//!
//! Produces YAML consumed by both `claudius-self-update` (U19c) and the
//! release workflow's multi-arch manifest merge job:
//!
//! ```yaml
//! version: 0.3.330
//! files:
//!   - url: Claudius-Native-0.3.330-mac-arm64.zip
//!     sha512: <base64-encoded SHA-512>
//!     size: 12345678
//! path: Claudius-Native-0.3.330-mac-arm64.zip
//! sha512: <base64-encoded SHA-512>
//! releaseDate: '2026-12-07T04:00:00.000Z'
//! ```
//!
//! The `sha512` digest is padded standard base64, identical to Node's
//! `crypto.createHash('sha512').update(buf).digest('base64')`.
//!
//! A file may also carry `signature` (U19g), after `size`: base64 of the
//! Ed25519 signature over the zip, written by `claudius-bundle sign-update`
//! ([`crate::update_signature`]) into a manifest this module wrote, which
//! [`UpdateManifest::parse`] reads back.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use base64::Engine as _;
use sha2::{Digest, Sha512};

/// Default filename for the native macOS update manifest (matching
/// `claudius_self_update::feed::DEFAULT_MANIFEST`).
pub const DEFAULT_MANIFEST_FILENAME: &str = "latest-native-mac.yml";

/// Computes the padded standard base64 SHA-512 digest of `bytes`, matching
/// Node's `crypto.createHash('sha512').update(buf).digest('base64')`.
pub fn sha512_base64_bytes(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes))
}

/// Streams `reader` through SHA-512 in fixed-size chunks and returns
/// `(sha512_base64, byte_size)`.
pub fn sha512_base64_and_size_reader<R: Read>(mut reader: R) -> io::Result<(String, u64)> {
    let mut hasher = Sha512::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    let digest = base64::engine::general_purpose::STANDARD.encode(hasher.finalize());
    Ok((digest, total))
}

/// Computes `(sha512_base64, byte_size)` for the file at `path` by streaming
/// its contents.
pub fn sha512_base64_and_size_file(path: &Path) -> anyhow::Result<(String, u64)> {
    let file = File::open(path)
        .with_context(|| format!("failed to open {} for sha512", path.display()))?;
    sha512_base64_and_size_reader(file)
        .with_context(|| format!("failed to read {} for sha512", path.display()))
}

/// Formats `time` as an ISO-8601 UTC timestamp with millisecond precision
/// (`YYYY-MM-DDTHH:MM:SS.mmmZ`), matching JS `Date.prototype.toISOString()`.
pub fn format_system_time_iso8601(time: SystemTime) -> String {
    let dur = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let total_secs = dur.as_secs();
    let millis = dur.subsec_millis();

    let days = (total_secs / 86_400) as i64;
    let secs_of_day = total_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Current UTC wall-clock timestamp formatted as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn utc_now_iso8601() -> String {
    format_system_time_iso8601(SystemTime::now())
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// One entry in the manifest's `files` sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestFile {
    /// Bare asset filename (e.g. `Claudius-Native-0.3.330-mac-arm64.zip`).
    pub url: String,
    /// Padded standard base64 SHA-512 digest of the asset.
    pub sha512: String,
    /// Exact byte length of the asset.
    pub size: u64,
    /// Base64 Ed25519 signature over the asset (U19g), once signed.
    pub signature: Option<String>,
}

impl ManifestFile {
    /// Constructs a [`ManifestFile`] by hashing and measuring `path` on disk.
    /// When `url` is `None`, the basename of `path` is used.
    pub fn from_file(path: &Path, url: Option<String>) -> anyhow::Result<Self> {
        let url = match url {
            Some(u) => u,
            None => path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "archive path {} has no valid UTF-8 filename",
                        path.display()
                    )
                })?,
        };
        let (sha512, size) = sha512_base64_and_size_file(path)?;
        Ok(Self {
            url,
            sha512,
            size,
            signature: None,
        })
    }
}

/// Electron-builder `latest-mac.yml` / `latest-native-mac.yml` manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateManifest {
    pub version: String,
    pub files: Vec<ManifestFile>,
    pub path: String,
    pub sha512: String,
    pub release_date: String,
}

impl UpdateManifest {
    /// Builds a single-arch manifest where top-level `path` and `sha512` mirror
    /// the single entry in `files`.
    pub fn single(
        version: impl Into<String>,
        file: ManifestFile,
        release_date: impl Into<String>,
    ) -> anyhow::Result<Self> {
        let manifest = Self {
            version: version.into(),
            path: file.url.clone(),
            sha512: file.sha512.clone(),
            files: vec![file],
            release_date: release_date.into(),
        };
        manifest.validate()?;
        Ok(manifest)
    }

    /// Builds a single-arch manifest directly from an archive file on disk.
    pub fn from_archive_file(
        version: impl Into<String>,
        archive_path: &Path,
        url: Option<String>,
        release_date: Option<String>,
    ) -> anyhow::Result<Self> {
        let file = ManifestFile::from_file(archive_path, url)?;
        let release_date = release_date.unwrap_or_else(utc_now_iso8601);
        Self::single(version, file, release_date)
    }

    /// Validates that required manifest fields are present and non-empty.
    pub fn validate(&self) -> anyhow::Result<()> {
        if self.version.trim().is_empty() {
            bail!("manifest version must not be empty");
        }
        if self.files.is_empty() {
            bail!("manifest files list must not be empty");
        }
        for file in &self.files {
            if file.url.trim().is_empty() {
                bail!("manifest file url must not be empty");
            }
            if file.sha512.trim().is_empty() {
                bail!("manifest file sha512 must not be empty");
            }
            if file
                .signature
                .as_deref()
                .is_some_and(|s| s.trim().is_empty())
            {
                bail!("manifest file signature must not be empty");
            }
        }
        if self.path.trim().is_empty() {
            bail!("manifest path must not be empty");
        }
        if self.sha512.trim().is_empty() {
            bail!("manifest sha512 must not be empty");
        }
        if self.release_date.trim().is_empty() {
            bail!("manifest releaseDate must not be empty");
        }
        Ok(())
    }

    /// Renders the manifest as YAML in electron-builder's `latest-mac.yml` shape.
    pub fn render_yaml(&self) -> anyhow::Result<String> {
        self.validate()?;
        let mut out = String::new();
        writeln!(out, "version: {}", yaml_scalar(&self.version))?;
        writeln!(out, "files:")?;
        for file in &self.files {
            writeln!(out, "  - url: {}", yaml_scalar(&file.url))?;
            writeln!(out, "    sha512: {}", yaml_scalar(&file.sha512))?;
            writeln!(out, "    size: {}", file.size)?;
            if let Some(signature) = &file.signature {
                writeln!(out, "    signature: {}", yaml_scalar(signature))?;
            }
        }
        writeln!(out, "path: {}", yaml_scalar(&self.path))?;
        writeln!(out, "sha512: {}", yaml_scalar(&self.sha512))?;
        // Single-quoted as electron-builder emits it, so YAML 1.1 parsers
        // preserve `releaseDate` as a string rather than a timestamp object.
        writeln!(
            out,
            "releaseDate: {}",
            yaml_single_quoted(&self.release_date)
        )?;
        Ok(out)
    }

    /// Renders and writes the manifest YAML to `path`, creating parent
    /// directories as needed.
    pub fn write_to(&self, path: &Path) -> anyhow::Result<()> {
        let yaml = self.render_yaml()?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
        fs::write(path, yaml.as_bytes())
            .with_context(|| format!("failed to write manifest {}", path.display()))?;
        Ok(())
    }
}

impl UpdateManifest {
    /// Reads back a manifest [`UpdateManifest::render_yaml`] wrote (its
    /// exact shape: the keys in that order, plain or single-quoted
    /// scalars), so `sign-update` can add a signature to it. Anything else
    /// (a hand-edited file, the release job's merged multi-arch manifest)
    /// is an error rather than a guess.
    pub fn parse(yaml: &str) -> anyhow::Result<Self> {
        let mut lines = yaml.lines().peekable();
        let version = expect_field(&mut lines, "version: ")?;
        if lines.next() != Some("files:") {
            bail!("expected `files:` on a line of its own in the manifest");
        }
        let mut files = Vec::new();
        while lines.peek().is_some_and(|l| l.starts_with("  - url: ")) {
            let url = parse_scalar(&lines.next().unwrap()["  - url: ".len()..])?;
            let sha512 = expect_field(&mut lines, "    sha512: ")?;
            let size_text = expect_field(&mut lines, "    size: ")?;
            let size = size_text
                .parse::<u64>()
                .with_context(|| format!("manifest size {size_text:?} is not a byte count"))?;
            let signature = match lines.peek() {
                Some(l) if l.starts_with("    signature: ") => {
                    Some(expect_field(&mut lines, "    signature: ")?)
                }
                _ => None,
            };
            files.push(ManifestFile {
                url,
                sha512,
                size,
                signature,
            });
        }
        let path = expect_field(&mut lines, "path: ")?;
        let sha512 = expect_field(&mut lines, "sha512: ")?;
        let release_date = expect_field(&mut lines, "releaseDate: ")?;
        if let Some(extra) = lines.find(|l| !l.trim().is_empty()) {
            bail!("unexpected line after releaseDate in the manifest: {extra:?}");
        }
        let manifest = Self {
            version,
            files,
            path,
            sha512,
            release_date,
        };
        manifest.validate()?;
        Ok(manifest)
    }
}

fn expect_field<'a>(
    lines: &mut impl Iterator<Item = &'a str>,
    prefix: &str,
) -> anyhow::Result<String> {
    let line = lines
        .next()
        .ok_or_else(|| anyhow::anyhow!("manifest ends before `{}`", prefix.trim()))?;
    let rest = line.strip_prefix(prefix).ok_or_else(|| {
        anyhow::anyhow!("expected `{}` in the manifest, got {line:?}", prefix.trim())
    })?;
    parse_scalar(rest)
}

/// The scalars [`yaml_scalar`] and [`yaml_single_quoted`] write: plain, or
/// single-quoted with `''` for a quote.
fn parse_scalar(text: &str) -> anyhow::Result<String> {
    if let Some(inner) = text.strip_prefix('\'') {
        let inner = inner
            .strip_suffix('\'')
            .ok_or_else(|| anyhow::anyhow!("unterminated quoted scalar {text:?}"))?;
        if inner.replace("''", "").contains('\'') {
            bail!("stray quote in scalar {text:?}");
        }
        return Ok(inner.replace("''", "'"));
    }
    Ok(text.to_owned())
}

fn yaml_single_quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Emits a plain YAML scalar when `s` is unambiguously a plain string (matching
/// electron-builder's `js-yaml` output for versions, filenames, and base64
/// digests), and single-quotes otherwise.
fn yaml_scalar(s: &str) -> String {
    if is_safe_plain_yaml_string(s) {
        s.to_owned()
    } else {
        yaml_single_quoted(s)
    }
}

fn is_safe_plain_yaml_string(s: &str) -> bool {
    if s.is_empty() || s.trim() != s {
        return false;
    }
    if s.contains('\n') || s.contains('\r') || s.contains('\t') {
        return false;
    }
    // Reject YAML boolean/null literals and pure numeric scalars so YAML
    // parsers always decode the field as a string.
    let lower = s.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "null" | "~" | "true" | "false" | "yes" | "no" | "on" | "off" | ".nan" | ".inf" | "-.inf"
    ) {
        return false;
    }
    if s.parse::<f64>().is_ok() {
        return false;
    }
    let first = s.as_bytes()[0];
    if matches!(
        first,
        b'-' | b'?'
            | b':'
            | b','
            | b'['
            | b']'
            | b'{'
            | b'}'
            | b'#'
            | b'&'
            | b'*'
            | b'!'
            | b'|'
            | b'>'
            | b'\''
            | b'"'
            | b'%'
            | b'@'
            | b'`'
    ) {
        return false;
    }
    // Allow typical version / filename / base64 characters without `: ` or ` #`.
    if s.contains(": ") || s.contains(" #") || s.ends_with(':') {
        return false;
    }
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_./+=:".contains(&b))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn sha512_base64_matches_known_vectors() {
        // Known SHA-512 base64 digests (identical to Node's
        // `crypto.createHash('sha512').update(...).digest('base64')`):
        // empty buffer
        assert_eq!(
            sha512_base64_bytes(b""),
            "z4PhNX7vuL3xVChQ1m2AB9Yg5AULVxXcg/SpIdNs6c5H0NE8XYXysP+DGNKHfuwvY7kxvUdBeoGlODJ6+SfaPg=="
        );
        // "abc" (FIPS 180-4)
        assert_eq!(
            sha512_base64_bytes(b"abc"),
            "3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw=="
        );
        // "hello world\n"
        assert_eq!(
            sha512_base64_bytes(b"hello world\n"),
            "2zl0qX8kB7fK4a5jfAAwaHoRkTJ01XhJJVjjnBbAF96E6s3Ixi/jTuThK0sUKIF/Cbaidgw/imZM6ulNJDSlkw=="
        );
        // streaming reader matches slice helper and reports exact size
        let payload = b"Claudius Native U20d archive payload\n";
        let (digest, size) = sha512_base64_and_size_reader(&payload[..]).unwrap();
        assert_eq!(
            digest,
            "bN9YLCvRqkXENl3eMP9iY1iQumiAg+YYDAbf5ITpG5FOIUoR+Jh+DTIz1wZkYfXgIBb3weKDkuYOR1kSff9pIw=="
        );
        assert_eq!(size, payload.len() as u64);
    }

    #[test]
    fn format_system_time_iso8601_handles_epoch_leap_year_and_millis() {
        assert_eq!(
            format_system_time_iso8601(UNIX_EPOCH),
            "1970-01-01T00:00:00.000Z"
        );
        // 2024-02-29T12:34:56.789Z == 1709210096.789
        let leap = UNIX_EPOCH + Duration::new(1_709_210_096, 789_000_000);
        assert_eq!(format_system_time_iso8601(leap), "2024-02-29T12:34:56.789Z");
        // 2026-12-07T04:00:00.000Z == 1796616000
        let dec = UNIX_EPOCH + Duration::from_secs(1_796_616_000);
        assert_eq!(format_system_time_iso8601(dec), "2026-12-07T04:00:00.000Z");
    }

    #[test]
    fn yaml_scalar_quotes_special_values_and_leaves_plain_tokens_unquoted() {
        assert_eq!(yaml_scalar("0.3.330"), "0.3.330");
        assert_eq!(
            yaml_scalar("Claudius-Native-0.3.330-mac-arm64.zip"),
            "Claudius-Native-0.3.330-mac-arm64.zip"
        );
        assert_eq!(
            yaml_scalar(
                "z4PhNX7vuL3xVChQ1m2AB9Yg5AULVxXcg/SpIdNs6c5H0NE8XYXysP+DGNKHfuwvY7kxvUdBeoGlODJ6+SfaPg=="
            ),
            "z4PhNX7vuL3xVChQ1m2AB9Yg5AULVxXcg/SpIdNs6c5H0NE8XYXysP+DGNKHfuwvY7kxvUdBeoGlODJ6+SfaPg=="
        );
        assert_eq!(yaml_scalar("1.0"), "'1.0'");
        assert_eq!(yaml_scalar("Claudius Native.zip"), "'Claudius Native.zip'");
        assert_eq!(yaml_scalar("a'b"), "'a''b'");
    }
}
