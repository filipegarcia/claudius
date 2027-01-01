//! An update that hasn't come to its end, in
//! `<root>/.claudius/updater/unfinished.json` (GF405, GF650). The TS has
//! nothing like it.
//!
//! `updater.json` can't hold this: the TS server writes it too, drops the
//! members it doesn't know, clears `lastError` at each check and `recovery`
//! at each start. This file is the Rust server's own. It is written before
//! an update changes anything, so one that was cut off is known as well, and
//! goes once the local edits are back and the build has run. [`overlay`]
//! shows it through the members the pages already know.

use serde_json::{Map, Value, json};

use crate::updater::git;
use crate::updater::lock::{lock_dir, make_lock_dir, replace_file};
use crate::updater::settings::UpdaterState;
use crate::{js_num, now_ms};

const FILE: &str = "unfinished.json";

/// Where the local edits of an update are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// In the stash, not back yet.
    Aside,
    /// The tracked ones are back, perhaps with conflict markers; the
    /// untracked ones aren't yet.
    Untracked,
    /// Back, with conflict markers in some files.
    Conflicts,
}

/// The local edits an update set aside, see [`super::edits`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edits {
    /// The entry's message, unique: how it is found after a crash.
    pub label: String,
    /// The entry's commit, once known.
    pub sha: Option<String>,
    pub stage: Stage,
    /// Untracked files that are only in the entry, because the update brought
    /// a file of the same name.
    pub kept: Vec<String>,
}

impl Edits {
    /// Whether all of them are in the tree, if with markers.
    pub fn back(&self) -> bool {
        self.stage == Stage::Conflicts && self.kept.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unfinished {
    pub at: f64,
    pub from_sha: Value,
    /// HEAD when it failed (`None`: it was cut off).
    pub to_sha: Option<String>,
    /// `install` or `build`: what is still to be done.
    pub phase: String,
    pub detail: String,
    pub edits: Option<Edits>,
}

impl Unfinished {
    pub fn new(from_sha: Value) -> Unfinished {
        Unfinished {
            at: now_ms() as f64,
            from_sha,
            to_sha: None,
            phase: "install".to_owned(),
            detail: "the last update was cut off before its end".to_owned(),
            edits: None,
        }
    }

    pub fn load(root: &str) -> Option<Unfinished> {
        let text = std::fs::read_to_string(lock_dir(root).join(FILE)).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let edits = v.get("edits").filter(|e| e.is_object()).and_then(|e| {
            Some(Edits {
                label: text(e, "label")?,
                sha: text(e, "sha"),
                stage: match e.get("stage")?.as_str()? {
                    "conflicts" => Stage::Conflicts,
                    "untracked" => Stage::Untracked,
                    _ => Stage::Aside,
                },
                kept: e
                    .get("kept")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|p| p.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
            })
        });
        Some(Unfinished {
            at: v.get("at")?.as_f64()?,
            from_sha: v.get("fromSha")?.clone(),
            to_sha: text(&v, "toSha"),
            phase: text(&v, "phase")?,
            detail: text(&v, "detail")?,
            edits,
        })
    }

    pub fn save(&self, root: &str) -> Result<(), String> {
        let edits = self.edits.as_ref().map(|e| {
            json!({
                "label": e.label,
                "sha": e.sha,
                "stage": match e.stage {
                    Stage::Aside => "aside",
                    Stage::Untracked => "untracked",
                    Stage::Conflicts => "conflicts",
                },
                "kept": e.kept,
            })
        });
        let v = json!({
            "at": js_num(self.at),
            "fromSha": self.from_sha,
            "toSha": self.to_sha,
            "phase": self.phase,
            "detail": self.detail,
            "edits": edits,
        });
        let dir = lock_dir(root);
        if make_lock_dir(root) && replace_file(&dir, FILE, &format!("{v}\n")) {
            Ok(())
        } else {
            Err(format!("can't write {}", dir.join(FILE).display()))
        }
    }

    pub fn clear(root: &str) {
        let _ = std::fs::remove_file(lock_dir(root).join(FILE));
    }

    /// Whether something else finished it: a later update of the TS server's,
    /// or the user, who went back to another commit. Never while edits are in
    /// the stash.
    pub async fn outdated(&self, root: &str, last_update_at: Option<f64>) -> bool {
        if self.edits.is_some() {
            return false;
        }
        if last_update_at.is_some_and(|at| at > self.at) {
            return true;
        }
        match &self.to_sha {
            Some(to) => !git::is_ancestor(root, to, "HEAD").await,
            None => false,
        }
    }
}

/// Show `root`'s unfinished update in `state`, the answer of `GET
/// /api/updater/status`. Edits that are only in the stash come as
/// `lastError`, which names the entry; a missing install or build as
/// `recovery`. Conflicts tell more than a missing build, not more than that
/// edits are missing.
pub async fn overlay(root: &str, state: &mut UpdaterState, head: Option<&str>) {
    let Some(u) = Unfinished::load(root) else {
        return;
    };
    if u.outdated(root, state.last_update_at).await {
        return;
    }
    if let Some(edits) = &u.edits
        && !edits.back()
    {
        let place = edits.place(root);
        if let Some(Value::Object(conflicts)) = &mut state.conflicts {
            let detail = conflicts.get("detail").and_then(Value::as_str);
            let detail = format!("{}\n{place}", detail.unwrap_or_default());
            conflicts.insert("detail".into(), detail.into());
        }
        state.last_error = Some(format!("merge: {place}"));
        state.recovery = None;
        return;
    }
    if state.conflicts.is_some() {
        return;
    }
    if state.recovery.is_none() {
        let to = u.to_sha.clone().or_else(|| head.map(str::to_owned));
        let mut m = Map::new();
        m.insert("phase".into(), u.phase.clone().into());
        m.insert("fromSha".into(), u.from_sha.clone());
        m.insert("toSha".into(), to.unwrap_or_default().into());
        m.insert("detail".into(), u.detail.clone().into());
        m.insert("detectedAt".into(), js_num(u.at));
        state.recovery = Some(Value::Object(m));
    }
    if state.last_error.is_none() {
        state.last_error = Some(format!("{}: {}", u.phase, u.detail));
    }
}
