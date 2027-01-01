//! Publishing a customization into the live source: port of
//! `publishCustomization` (`lib/server/customization-publish.ts`, D14;
//! `computeDiff` is [`Store::compute_diff`], D13).
//!
//! What is written comes from [`customization_files::plan`]: the user's own
//! edits, and only where the live file is the one they were made on. A
//! conflict refuses the whole publish before anything is written (GF248).
//!
//! The base files a publish overwrites are copied to
//! `<root>/<id>/.publishes/<pubId>/snapshot/` first, then the whole publish
//! is recorded in the index with `inProgress: true`, then the files are
//! copied over the live source. So one that stops half way can be reverted,
//! and its customization can't be deleted (GF442); the TS records it last.
//! At the end the live tree is hashed (the TS upgrade check's `baseHash`; a
//! tree that can't be hashed leaves it empty), `manifest.json` is written and
//! `inProgress` goes, which leaves the TS's record.

use anyhow::{anyhow, bail};
use serde_json::{Value, json};

use crate::customization_files::{self, Edit, Refused, is_cut_off, put};
use crate::customizations::{DiffError, Store, hash_tree};
use crate::node_fs::{self, FsError};
use crate::{js_string, log, node_path};

fn fs_error(e: FsError) -> anyhow::Error {
    anyhow!(e.message)
}

/// `computeDiff`'s error as TS throws it.
pub fn diff_error(e: DiffError) -> anyhow::Error {
    match e {
        DiffError::Fs(e) => fs_error(e),
        DiffError::Outside => anyhow!("path outside allowed root"),
    }
}

/// Up to three paths, and how many more.
fn some_paths(edits: &[Edit]) -> String {
    let mut out: Vec<&str> = edits.iter().take(3).map(|e| e.path.as_str()).collect();
    let more = format!("{} more", edits.len().saturating_sub(3));
    if edits.len() > 3 {
        out.push(&more);
    }
    out.join(", ")
}

/// `publishCustomization(id)` into the live source dir `live`: the
/// `PublishRecord` it stored. [`Refused`] when nothing was written because
/// the user has to do something first.
pub fn publish_customization(store: &Store, live: &str, id: &str) -> anyhow::Result<Value> {
    if store.list_publishes(Some(id))?.iter().any(is_cut_off) {
        bail!(Refused(
            "An earlier publish of this customization stopped half way. Revert it, then publish again."
                .into()
        ));
    }
    let plan = customization_files::plan(store, live, id)?;
    if !plan.conflicts.is_empty() {
        bail!(Refused(format!(
            "Nothing was published: these files are changed here and in Claudius itself, or it can't tell which: {}. Use \"Auto-fix conflicts\" under \"Sync from base\" to bring them together, then publish again.",
            some_paths(&plan.conflicts)
        )));
    }
    if !plan.links.is_empty() {
        bail!(Refused(format!(
            "Nothing was published: in Claudius itself these are links, or in a linked folder: {}.",
            some_paths(&plan.links)
        )));
    }
    if plan.write.is_empty() {
        bail!("nothing to publish");
    }
    let src = store.customization_src_dir(id);
    let publish_id = store.new_publish_id();
    let pub_root = node_path::join(&[&store.customization_publishes_dir(id), &publish_id]);
    let snapshot_root = node_path::join(&[&pub_root, "snapshot"]);
    node_fs::mkdir_recursive(&snapshot_root, 0o777).map_err(fs_error)?;
    for e in &plan.write {
        if let Some(hash) = &e.live {
            let to = node_path::join(&[&snapshot_root, &e.path]);
            put(&node_path::join(&[live, &e.path]), hash, &to, None)?;
        }
    }
    let files: Vec<Value> = plan
        .write
        .iter()
        .map(|e| json!({"path": e.path, "baseHash": e.live, "customHash": e.custom}))
        .collect();
    let published_at = store.now();
    store.record_publish(&json!({
        "id": publish_id,
        "customizationId": id,
        "publishedAt": published_at,
        "revertedAt": null,
        "baseHash": "",
        "files": files,
        "snapshotDir": snapshot_root,
        "inProgress": true,
    }))?;
    for e in &plan.write {
        let from = node_path::join(&[&src, &e.path]);
        let to = node_path::join(&[live, &e.path]);
        put(&from, &e.custom, &to, e.live.as_deref()).map_err(|err| {
            anyhow!("The publish stopped half way: {err}. Revert it to put the files back.")
        })?;
    }
    let base_hash = hash_tree(live).unwrap_or_else(|e| {
        tracing::warn!(target: log::API, "[customizations] could not hash live source: {}", e.message);
        String::new()
    });
    let manifest = json!({
        "publishId": publish_id,
        "customizationId": id,
        "publishedAt": published_at,
        "files": files,
        "baseHashAfterPublish": base_hash,
    });
    node_fs::write_file(
        &node_path::join(&[&pub_root, "manifest.json"]),
        &(js_string::stringify_pretty(&manifest) + "\n"),
        0o666,
    )
    .map_err(fs_error)?;
    store
        .finish_publish(&publish_id, &base_hash)?
        .ok_or_else(|| anyhow!("the record of publish {publish_id} is gone"))
}
