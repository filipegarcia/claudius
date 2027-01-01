//! Reverting a publish: port of `lib/server/customization-revert.ts` (D14).
//! Like TS, it runs the standalone `<live>/bin/claudius-revert` script (the
//! same one `make claudius-revert` runs), in the live source dir, through
//! `execFileP` (60 s, 8 MiB per stream), so its stdout and stderr come back
//! and a failure is `Command failed: <node> <script> …\n<stderr>`.
//!
//! TS runs the script on `process.execPath`, the node serving Next. This
//! process isn't a node, so it uses the build's launcher
//! ([`crate::customization_build::resolve_launcher`]: the first `node` on
//! `PATH`, the usual install dirs, then bun); with none it tries `node`,
//! which fails as `spawn node ENOENT`.
//!
//! The script copies the snapshot back without looking at what it writes
//! over, so [`prepare_revert`] looks first (GF249): a file edited since the
//! publish is copied to `<root>/.kept/`, and a revert that would undo a newer
//! publish, or that lacks a snapshot, is refused.

use std::path::Path;

use anyhow::{anyhow, bail};
use serde_json::Value;

use crate::customization_build::resolve_launcher;
use crate::customization_files::{Refused, record_files};
use crate::customizations::{Store, hash_file_or_null};
use crate::exec_file::{ExecFileError, ExecFileOptions, ExecFileOutput, exec_file};
use crate::{node_fs, node_path};

const TIMEOUT_MS: u64 = 60_000;
const MAX_BUFFER: usize = 8 * 1024 * 1024;

/// The program that runs the revert script.
pub fn node_program() -> String {
    resolve_launcher().map_or_else(|| "node".to_owned(), |l| l.bin)
}

/// `<live>/bin/claudius-revert`.
pub fn revert_script(live: &str) -> String {
    node_path::join(&[live, "bin", "claudius-revert"])
}

async fn run(node: &str, live: &str, args: &[&str]) -> Result<ExecFileOutput, ExecFileError> {
    let script = revert_script(live);
    let mut argv = vec![script.as_str()];
    argv.extend_from_slice(args);
    argv.extend_from_slice(&["--live", live]);
    exec_file(
        node,
        &argv,
        ExecFileOptions {
            cwd: Some(Path::new(live)),
            timeout_ms: TIMEOUT_MS,
            max_buffer: MAX_BUFFER,
        },
    )
    .await
}

/// `revertPublish(publishId)` on `node`: `<script> --id <id> --live <live>`.
pub async fn revert_publish(
    node: &str,
    live: &str,
    publish_id: &str,
) -> Result<ExecFileOutput, ExecFileError> {
    run(node, live, &["--id", publish_id]).await
}

/// `revertLast()` on `node`: `<script> --last --live <live>`.
pub async fn revert_last(node: &str, live: &str) -> Result<ExecFileOutput, ExecFileError> {
    run(node, live, &["--last"]).await
}

/// What a revert of the publish `p` may go ahead with: where the files that
/// were edited after it have been copied to, if there were any. [`Refused`]
/// when it can't put the source back as it was; nothing is changed then.
pub fn prepare_revert(store: &Store, live: &str, p: &Value) -> anyhow::Result<Option<String>> {
    let live = node_path::resolve(&[live]);
    // Newer: after it in the order the publishes are reverted in.
    let active = store.active_publishes_ordered()?;
    let Some(at) = active.iter().position(|a| a.get("id") == p.get("id")) else {
        return Ok(None); // Reverted meanwhile: the script only says so.
    };
    let newer = &active[at + 1..];
    let snapshots = p.get("snapshotDir").and_then(Value::as_str).unwrap_or("");
    let mut edited = Vec::new();
    for (path, base, custom) in record_files(p) {
        if let Some(n) = newer
            .iter()
            .find(|n| record_files(n).any(|(other, _, _)| other == path))
        {
            let id = n.get("id").and_then(Value::as_str).unwrap_or("?");
            bail!(Refused(format!(
                "A newer publish ({id}) also changed {path}. Revert that one first."
            )));
        }
        let target = node_path::resolve(&[&live, path]);
        if !target.starts_with(&format!("{live}/")) {
            bail!(Refused(format!("{path} is outside Claudius's source.")));
        }
        let now = hash_file_or_null(&target).map_err(|e| anyhow!(e.message))?;
        if let Some(base) = base {
            let snapshot = node_path::join(&[snapshots, path]);
            // One that can't be read is as good as damaged.
            let kept = hash_file_or_null(&snapshot).unwrap_or_else(|_| Some(String::new()));
            // The script passes over a missing one: fine if there's nothing
            // to put back.
            let missing = kept.is_none() && now.as_deref() != Some(base);
            if missing || kept.is_some_and(|k| k != base) {
                bail!(Refused(format!(
                    "Can't revert: the saved original of {path} is missing or damaged. Nothing was changed."
                )));
            }
        }
        if now.is_some() && now.as_deref() != custom && now.as_deref() != base {
            edited.push((path, target));
        }
    }
    if edited.is_empty() {
        return Ok(None);
    }
    let dir = node_path::join(&[store.root(), ".kept", &store.now().to_string()]);
    for (path, target) in edited {
        let to = node_path::resolve(&[&dir, path]);
        if !to.starts_with(&format!("{dir}/")) {
            bail!(Refused(format!("{path} is outside Claudius's source.")));
        }
        node_fs::mkdir_recursive(&node_path::dirname(&to), 0o777)
            .and_then(|()| node_fs::copy_file(&target, &to))
            .map_err(|e| anyhow!(e.message))?;
    }
    tracing::info!("files edited after a publish were copied to {dir} before its revert");
    Ok(Some(dir))
}
