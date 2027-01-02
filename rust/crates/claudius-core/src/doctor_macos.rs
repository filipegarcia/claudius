//! `lib/server/doctor-macos.ts` (CC 2.1.352 parity): macOS-only doctor checks
//! for `fseventsd` memory usage and slow shell startup without startup files.
//!
//! - `fseventsd-memory`: reads `fseventsd`'s MEM column from
//!   `/usr/bin/top -l 1 -stats command,mem` and warns above
//!   [`FSEVENTSD_WARN_BYTES`].
//! - `shell-start`: times `$SHELL` starting without its startup files
//!   (`zsh -f`, `bash --norc --noprofile`, else `/bin/sh`), keeps the fastest
//!   of [`SHELL_START_RUNS`] runs, and warns above [`SHELL_START_WARN_MS`].
//!
//! Every probe failure (missing binary, unparseable output, non-zero exit)
//! omits the row so these checks never break `/api/doctor`.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::exec_file::{self, ExecFileOptions};
use crate::node_path;

/// 1 GB threshold for `fseventsd` memory warning.
pub const FSEVENTSD_WARN_BYTES: u64 = 1024 * 1024 * 1024;
/// 150 ms threshold for shell start warning.
pub const SHELL_START_WARN_MS: f64 = 150.0;
/// Number of sequential shell-start timings to take.
pub const SHELL_START_RUNS: usize = 3;

const TOP_TIMEOUT_MS: u64 = 5_000;
/// Timeout per shell start run (ms).
pub const SHELL_RUN_TIMEOUT_MS: u64 = 2_000;

const FSEVENTSD_PREFIX: &str = "Memory used by macOS's file-watching service (fseventsd): ";
const FSEVENTSD_FIX: &str = "Restart this Mac, or run sudo killall fseventsd to restart only that service, then restart Claudius so it and its sessions pick up file changes again.";
const SHELL_PREFIX: &str = "Shell start, without startup files: ";
const SHELL_FIX: &str = "That normally takes under 150 ms; slow starts delay the commands and hooks Claude Code runs. A common cause is security software that scans every new process — if it stays slow when the machine is idle, show this to your IT team.";

static FSEVENTSD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^fseventsd +(\d+)([BKMG])\+?").expect("FSEVENTSD_RE"));

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacosDoctorCheck {
    pub id: &'static str,
    pub label: &'static str,
    pub status: &'static str,
    pub detail: String,
}

impl MacosDoctorCheck {
    pub fn to_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("id".into(), json!(self.id));
        m.insert("label".into(), json!(self.label));
        m.insert("status".into(), json!(self.status));
        m.insert("detail".into(), json!(self.detail));
        m
    }
}

fn js_round(x: f64) -> u64 {
    (x + 0.5).floor() as u64
}

/// `parseFseventsdBytes(topOutput)`: fseventsd's memory in bytes from
/// `top -l 1 -stats command,mem` output, or `None`.
pub fn parse_fseventsd_bytes(top_output: &str) -> Option<u64> {
    let caps = FSEVENTSD_RE.captures(top_output)?;
    let n: u64 = caps.get(1)?.as_str().parse().ok()?;
    let unit: u64 = match caps.get(2)?.as_str() {
        "B" => 1,
        "K" => 1024,
        "M" => 1024 * 1024,
        "G" => 1024 * 1024 * 1024,
        _ => return None,
    };
    n.checked_mul(unit)
}

/// `formatBytes(bytes)`.
pub fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * 1024 * 1024;
    if bytes >= GB {
        format!(
            "{} GB",
            crate::model_recognition::to_fixed_1(bytes as f64 / GB as f64)
        )
    } else if bytes >= MB {
        format!("{} MB", js_round(bytes as f64 / MB as f64))
    } else if bytes >= KB {
        format!("{} KB", js_round(bytes as f64 / KB as f64))
    } else {
        format!("{bytes} B")
    }
}

/// `classifyFseventsd(bytes)`.
pub fn classify_fseventsd(bytes: u64) -> MacosDoctorCheck {
    let over = bytes > FSEVENTSD_WARN_BYTES;
    let detail = if over {
        format!("{FSEVENTSD_PREFIX}{}. {FSEVENTSD_FIX}", format_bytes(bytes))
    } else {
        format!("{FSEVENTSD_PREFIX}{}", format_bytes(bytes))
    };
    MacosDoctorCheck {
        id: "fseventsd-memory",
        label: "macOS file watching (fseventsd)",
        status: if over { "warn" } else { "ok" },
        detail,
    }
}

/// `shellStartArgs(shellPath)`: the command that starts `shell_path` without
/// its startup files: zsh `-f`, bash `--norc --noprofile`, anything else (or
/// unset) → `/bin/sh -c exit`.
pub fn shell_start_args(shell_path: Option<&str>) -> (String, Vec<&'static str>) {
    let path = shell_path.filter(|s| !s.is_empty());
    let name = path.map(node_path::basename).unwrap_or_default();
    if let Some(p) = path {
        if name == "zsh" {
            return (p.to_owned(), vec!["-f", "-c", "exit"]);
        }
        if name == "bash" {
            return (p.to_owned(), vec!["--norc", "--noprofile", "-c", "exit"]);
        }
    }
    ("/bin/sh".to_owned(), vec!["-c", "exit"])
}

/// `classifyShellStart(fastestMs, command, runs, timedOut)`.
pub fn classify_shell_start(
    fastest_ms: f64,
    command: &str,
    runs: usize,
    timed_out: bool,
) -> MacosDoctorCheck {
    let slow = timed_out || fastest_ms > SHELL_START_WARN_MS;
    let timing = if timed_out {
        format!("over {SHELL_RUN_TIMEOUT_MS} ms ({command} timed out)")
    } else {
        format!("{} ms (fastest of {runs}, {command})", js_round(fastest_ms))
    };
    let detail = if slow {
        format!("{SHELL_PREFIX}{timing}. {SHELL_FIX}")
    } else {
        format!("{SHELL_PREFIX}{timing}")
    };
    MacosDoctorCheck {
        id: "shell-start",
        label: "Shell start",
        status: if slow { "warn" } else { "ok" },
        detail,
    }
}

async fn fseventsd_check() -> Option<MacosDoctorCheck> {
    let opts = ExecFileOptions {
        timeout_ms: TOP_TIMEOUT_MS,
        max_buffer: 4 * 1024 * 1024,
        ..ExecFileOptions::default()
    };
    let out = exec_file::exec_file("/usr/bin/top", &["-l", "1", "-stats", "command,mem"], opts)
        .await
        .ok()?;
    let bytes = parse_fseventsd_bytes(&out.stdout)?;
    Some(classify_fseventsd(bytes))
}

async fn shell_start_check(shell_env: Option<&str>) -> Option<MacosDoctorCheck> {
    let (file, args) = shell_start_args(shell_env);
    let command = format!("{} {}", node_path::basename(&file), args.join(" "));
    let mut fastest = f64::INFINITY;
    let opts = ExecFileOptions {
        timeout_ms: SHELL_RUN_TIMEOUT_MS,
        ..ExecFileOptions::default()
    };
    for i in 0..SHELL_START_RUNS {
        let t0 = Instant::now();
        match exec_file::exec_file(&file, &args, opts).await {
            Ok(_) => {
                let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
                if elapsed < fastest {
                    fastest = elapsed;
                }
            }
            Err(_) => {
                // Killed by our timeout -> warn rather than drop. Another
                // signal comes sooner (GF130).
                if t0.elapsed() >= Duration::from_millis(SHELL_RUN_TIMEOUT_MS) {
                    return Some(classify_shell_start(
                        SHELL_RUN_TIMEOUT_MS as f64,
                        &command,
                        i,
                        true,
                    ));
                }
                return None;
            }
        }
    }
    Some(classify_shell_start(
        fastest,
        &command,
        SHELL_START_RUNS,
        false,
    ))
}

/// `macosDoctorChecks(platform)`: runs the two macOS checks concurrently on
/// `darwin`; returns an empty list on other platforms.
pub async fn macos_doctor_checks(platform: &str, shell_env: Option<&str>) -> Vec<MacosDoctorCheck> {
    if platform != "darwin" || std::env::var("CLAUDIUS_SKIP_MACOS_DOCTOR").as_deref() == Ok("1") {
        return Vec::new();
    }
    let (fs_res, sh_res) = tokio::join!(fseventsd_check(), shell_start_check(shell_env));
    let mut out = Vec::with_capacity(2);
    if let Some(c) = fs_res {
        out.push(c);
    }
    if let Some(c) = sh_res {
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GF130: only our own time limit is a slow start.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_shell_killed_by_something_else_is_no_timeout() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let shell = dir.path().join("zsh");
        let run = async |script: &str| {
            std::fs::write(&shell, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
            shell_start_check(shell.to_str())
                .await
                .map(|c| (c.status, c.detail))
        };
        assert_eq!(run("kill -KILL $$").await, None);
        let (status, detail) = run("exec sleep 30").await.unwrap();
        assert_eq!(status, "warn");
        assert!(detail.contains("timed out"), "{detail}");
    }

    #[test]
    fn parses_top_output_units_and_plus_marker() {
        let sample = "COMMAND          MEM\nkernel_task      512M\nfseventsd        1234M+\nWindowServer     2G\n";
        assert_eq!(parse_fseventsd_bytes(sample), Some(1234 * 1024 * 1024));
        assert_eq!(
            parse_fseventsd_bytes("fseventsd 2G\n"),
            Some(2 * 1024 * 1024 * 1024)
        );
        assert_eq!(parse_fseventsd_bytes("fseventsd 64K\n"), Some(64 * 1024));
        assert_eq!(parse_fseventsd_bytes("fseventsd 512B\n"), Some(512));
        assert_eq!(parse_fseventsd_bytes("other_proc 10M\n"), None);
    }

    #[test]
    fn formats_bytes_like_ts() {
        assert_eq!(format_bytes(500), "500 B");
        assert_eq!(format_bytes(1024), "1 KB");
        assert_eq!(format_bytes(250 * 1024 * 1024), "250 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.0 GB");
        assert_eq!(format_bytes(2_500_000_000), "2.3 GB");
        // 2.25: `toFixed` rounds the tie up.
        assert_eq!(format_bytes(9 * 256 * 1024 * 1024), "2.3 GB");
    }

    #[test]
    fn classifies_fseventsd_at_and_above_threshold() {
        let ok = classify_fseventsd(FSEVENTSD_WARN_BYTES);
        assert_eq!(ok.id, "fseventsd-memory");
        assert_eq!(ok.status, "ok");
        assert_eq!(
            ok.detail,
            "Memory used by macOS's file-watching service (fseventsd): 1.0 GB"
        );

        let warn = classify_fseventsd(FSEVENTSD_WARN_BYTES + 1);
        assert_eq!(warn.status, "warn");
        assert!(warn.detail.contains("sudo killall fseventsd"));
    }

    #[test]
    fn shell_start_args_handles_zsh_bash_and_fallback() {
        assert_eq!(
            shell_start_args(Some("/bin/zsh")),
            ("/bin/zsh".into(), vec!["-f", "-c", "exit"])
        );
        assert_eq!(
            shell_start_args(Some("/opt/homebrew/bin/bash")),
            (
                "/opt/homebrew/bin/bash".into(),
                vec!["--norc", "--noprofile", "-c", "exit"]
            )
        );
        assert_eq!(
            shell_start_args(Some("/usr/local/bin/fish")),
            ("/bin/sh".into(), vec!["-c", "exit"])
        );
        assert_eq!(
            shell_start_args(None),
            ("/bin/sh".into(), vec!["-c", "exit"])
        );
    }

    #[test]
    fn classifies_shell_start_ok_warn_and_timeout() {
        let ok = classify_shell_start(150.0, "zsh -f -c exit", 3, false);
        assert_eq!(ok.id, "shell-start");
        assert_eq!(ok.status, "ok");
        assert_eq!(
            ok.detail,
            "Shell start, without startup files: 150 ms (fastest of 3, zsh -f -c exit)"
        );

        let warn = classify_shell_start(150.1, "zsh -f -c exit", 3, false);
        assert_eq!(warn.status, "warn");
        assert!(warn.detail.contains("security software"));

        let timed = classify_shell_start(2000.0, "zsh -f -c exit", 1, true);
        assert_eq!(timed.status, "warn");
        assert!(
            timed
                .detail
                .contains("over 2000 ms (zsh -f -c exit timed out)")
        );
    }

    #[tokio::test]
    async fn non_darwin_returns_empty() {
        assert!(
            macos_doctor_checks("linux", Some("/bin/zsh"))
                .await
                .is_empty()
        );
    }
}
