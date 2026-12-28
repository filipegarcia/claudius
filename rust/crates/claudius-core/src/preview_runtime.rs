//! The `node` and `bun` a packaged app runs Customize previews with: port of
//! `lib/server/preview-runtime.ts` (N16). The app used to ship both (252 MB);
//! the first preview now downloads them (74 MB) into
//! `<state dir>/preview-runtime/<tool>-<version>/<tool>`.
//!
//! Both backends read the same pins (`lib/server/preview-runtime.json`:
//! version, URL, SHA-256), and nothing is unpacked before its hash matches.
//! Only on with `CLAUDIUS_PREVIEW_RUNTIME=download`, which electron/main.ts
//! sets in packaged macOS builds. Starts run one at a time
//! ([`crate::preview_server`]), so there is no in-flight map here.

use std::sync::LazyLock;

use anyhow::{Context, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::exec_file::{ExecFileOptions, exec_file};
use crate::{customizations, node_path};

/// Turns the downloads on: `download`.
pub const RUNTIME_ENV: &str = "CLAUDIUS_PREVIEW_RUNTIME";
/// A slow line gets ten minutes per archive.
const DOWNLOAD_TIMEOUT_MS: u64 = 10 * 60_000;

/// One pinned archive, and the binary's path in it.
#[derive(Clone, Debug, Deserialize)]
pub struct Pin {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub member: String,
}

type Pins = std::collections::HashMap<String, std::collections::HashMap<String, Pin>>;

static PINS: LazyLock<Pins> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../lib/server/preview-runtime.json"))
        .expect("preview-runtime.json")
});

/// `previewRuntimePin(tool)` for `node` / `bun`.
fn pin(tool: &str) -> Option<&'static Pin> {
    if std::env::var_os(RUNTIME_ENV).is_none_or(|v| v != "download") {
        return None;
    }
    let platform = claudius_agent::binary::node_platform(std::env::consts::OS);
    let arch = claudius_agent::binary::node_arch(std::env::consts::ARCH);
    PINS.get(&format!("{platform}-{arch}"))?.get(tool)
}

/// `previewRuntimeRoot()`.
fn root() -> String {
    node_path::join(&[
        &node_path::dirname(&customizations::customizations_root()),
        "preview-runtime",
    ])
}

fn binary_path(root: &str, tool: &str, pin: &Pin) -> String {
    node_path::join(&[root, &format!("{tool}-{}", pin.version), tool])
}

/// `downloadedRuntime(tool)`: the binary, when it's on and already there.
pub fn downloaded(tool: &str) -> Option<String> {
    let bin = binary_path(&root(), tool, pin(tool)?);
    std::fs::metadata(&bin).is_ok().then_some(bin)
}

/// `ensurePreviewRuntime(tool)`: download it unless it's there. The line for
/// the preview's log, or `None` when nothing ran.
pub async fn ensure(tool: &str) -> anyhow::Result<Option<String>> {
    let Some(pin) = pin(tool) else {
        return Ok(None);
    };
    if downloaded(tool).is_some() {
        return Ok(None);
    }
    install(&root(), tool, pin).await?;
    Ok(Some(format!("downloaded {tool} {}", pin.version)))
}

/// `installRuntime(root, tool, pin)`.
pub async fn install(root: &str, tool: &str, pin: &Pin) -> anyhow::Result<String> {
    std::fs::create_dir_all(root)?;
    // Removed on drop, on every way out.
    let tmp = tempfile::Builder::new()
        .prefix(".download-")
        .tempdir_in(root)?;
    let dir = tmp.path();
    let archive = dir.join("archive.tgz");
    let version = &pin.version;
    let run = exec_file(
        "/usr/bin/curl",
        &[
            "-fsSL",
            "--retry",
            "2",
            "-o",
            &archive.to_string_lossy(),
            &pin.url,
        ],
        ExecFileOptions {
            timeout_ms: DOWNLOAD_TIMEOUT_MS,
            ..Default::default()
        },
    )
    .await;
    if let Err(e) = run {
        let why = match e.stderr.trim() {
            "" => "curl failed",
            s => s,
        };
        bail!(
            "could not download {tool} {version}, which the first preview needs ({why}). \
             Check your connection and try again."
        );
    }
    let sha256 = Sha256::digest(tokio::fs::read(&archive).await?)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if sha256 != pin.sha256 {
        bail!(
            "the {tool} {version} download is not the expected file (sha256 {sha256}); not using it"
        );
    }
    let out = dir.join("out");
    std::fs::create_dir(&out)?;
    exec_file(
        "/usr/bin/tar",
        &[
            "-xzf",
            &archive.to_string_lossy(),
            "-C",
            &out.to_string_lossy(),
            &pin.member,
        ],
        ExecFileOptions::default(),
    )
    .await
    .map_err(|e| anyhow::anyhow!("could not unpack {tool} {version}: {}", e.stderr.trim()))?;
    let bin = binary_path(root, tool, pin);
    let staged = dir.join("staged");
    std::fs::create_dir(&staged)?;
    std::fs::rename(out.join(&pin.member), staged.join(tool))
        .with_context(|| format!("no {} in the {tool} archive", pin.member))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(staged.join(tool), std::fs::Permissions::from_mode(0o755))?;
    }
    // Another Claudius may have finished the same download first.
    if let Err(e) = std::fs::rename(&staged, node_path::dirname(&bin))
        && std::fs::metadata(&bin).is_err()
    {
        return Err(e.into());
    }
    Ok(bin)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// A `file://` archive with `pkg/bin/tool` in it.
    fn archive(dir: &std::path::Path) -> Pin {
        std::fs::create_dir_all(dir.join("pkg/bin")).unwrap();
        std::fs::write(dir.join("pkg/bin/tool"), "#!/bin/sh\necho hi\n").unwrap();
        let tgz = dir.join("a.tgz");
        let st = std::process::Command::new("/usr/bin/tar")
            .args(["-czf", &tgz.to_string_lossy(), "-C"])
            .arg(dir)
            .arg("pkg")
            .status()
            .unwrap();
        assert!(st.success());
        let sha256 = Sha256::digest(std::fs::read(&tgz).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Pin {
            version: "1.2.3".into(),
            url: format!("file://{}", tgz.display()),
            sha256,
            member: "pkg/bin/tool".into(),
        }
    }

    #[tokio::test]
    async fn installs_a_matching_archive_and_refuses_any_other() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("rt");
        let root = root.to_str().unwrap();
        let pin = archive(t.path());

        let bad = Pin {
            sha256: "0".repeat(64),
            ..pin.clone()
        };
        let e = install(root, "node", &bad).await.unwrap_err().to_string();
        assert!(e.contains("is not the expected file"), "{e}");
        let gone = Pin {
            url: "file:///nope/x.tgz".into(),
            ..pin.clone()
        };
        let e = install(root, "node", &gone).await.unwrap_err().to_string();
        assert!(e.starts_with("could not download node 1.2.3"), "{e}");
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 0, "leftovers");

        // Twice: the second finds the first's.
        for _ in 0..2 {
            let bin = install(root, "node", &pin).await.unwrap();
            assert_eq!(bin, format!("{root}/node-1.2.3/node"));
            let out = std::process::Command::new(&bin).output().unwrap();
            assert_eq!(out.stdout, b"hi\n");
        }
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 1, "leftovers");
    }

    #[test]
    fn both_mac_archs_are_pinned() {
        for arch in ["darwin-arm64", "darwin-x64"] {
            for tool in ["node", "bun"] {
                let p = &PINS[arch][tool];
                assert!(p.url.starts_with("https://") && p.url.contains(&p.version));
                assert_eq!(p.sha256.len(), 64);
            }
        }
    }
}
