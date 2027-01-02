//! The import's progress (`ImportProgress`, lib/shared/settings-bundle.ts:167)
//! as `ImportHealDialog` (components/settings/ImportHealDialog.tsx) reads it:
//! paused on a hazard with the decision it needs, done with its audit
//! trail, or failed. `POST /api/settings/import`, `…/<id>/resolve` and
//! `GET …/<id>` all answer it.

use serde_json::{Value, json};

/// A workspace row as the dialog shows it (`id`, `name`, `rootPath`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportWorkspace {
    pub id: String,
    pub name: String,
    pub root_path: String,
}

impl ImportWorkspace {
    fn read(v: Option<&Value>) -> Self {
        let text = |k: &str| {
            v.and_then(|w| w.get(k))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        ImportWorkspace {
            id: text("id"),
            name: text("name"),
            root_path: text("rootPath"),
        }
    }
}

/// `ImportPause` (settings-bundle.ts:123): the hazard the import stopped on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportPause {
    /// The bundle's root path doesn't exist here.
    MissingRoot {
        ws_index: i64,
        workspace: ImportWorkspace,
    },
    /// The root path is a file or a device.
    NotADirectory {
        ws_index: i64,
        workspace: ImportWorkspace,
        root_path: String,
    },
    /// A workspace with the same id exists.
    IdCollision {
        ws_index: i64,
        incoming: ImportWorkspace,
        existing: ImportWorkspace,
    },
    /// A workspace already points at the folder.
    PathCollision {
        ws_index: i64,
        incoming: ImportWorkspace,
        existing: ImportWorkspace,
    },
}

impl ImportPause {
    /// `pause.wsIndex`: the workspace the decision is for.
    pub fn ws_index(&self) -> i64 {
        match self {
            ImportPause::MissingRoot { ws_index, .. }
            | ImportPause::NotADirectory { ws_index, .. }
            | ImportPause::IdCollision { ws_index, .. }
            | ImportPause::PathCollision { ws_index, .. } => *ws_index,
        }
    }
}

/// `ImportLogEntry` (settings-bundle.ts:158).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportLogEntry {
    pub workspace_id: String,
    pub action: String,
    pub note: Option<String>,
}

/// `ImportProgress` (settings-bundle.ts:167).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportProgress {
    Paused {
        import_id: String,
        pause: ImportPause,
        processed: i64,
        total: i64,
        log: Vec<ImportLogEntry>,
        /// The server asks everything before it writes: a cancel leaves every
        /// file as it was. The TS server doesn't (GF698).
        nothing_written: bool,
    },
    Done {
        import_id: String,
        processed: i64,
        total: i64,
        log: Vec<ImportLogEntry>,
    },
    Error {
        import_id: String,
        error: String,
        log: Vec<ImportLogEntry>,
    },
}

/// `ImportDecision` (settings-bundle.ts:151): what the user picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportDecision {
    Heal { new_root_path: String },
    Skip,
    Overwrite,
    Rename { new_name: String },
}

impl ImportDecision {
    /// The decision as `/resolve` reads it.
    pub fn to_json(&self) -> Value {
        match self {
            ImportDecision::Heal { new_root_path } => {
                json!({ "kind": "heal", "newRootPath": new_root_path })
            }
            ImportDecision::Skip => json!({ "kind": "skip" }),
            ImportDecision::Overwrite => json!({ "kind": "overwrite" }),
            ImportDecision::Rename { new_name } => json!({ "kind": "rename", "newName": new_name }),
        }
    }
}

fn int(v: &Value, key: &str) -> i64 {
    v.get(key).and_then(Value::as_f64).map_or(0, |n| n as i64)
}

fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn read_log(v: &Value) -> Vec<ImportLogEntry> {
    v.get("log")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|e| ImportLogEntry {
                    workspace_id: text(e, "workspaceId"),
                    action: text(e, "action"),
                    note: e
                        .get("note")
                        .and_then(Value::as_str)
                        .filter(|n| !n.is_empty())
                        .map(str::to_owned),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn read_pause(p: &Value) -> Option<ImportPause> {
    let ws_index = int(p, "wsIndex");
    Some(match p.get("kind").and_then(Value::as_str)? {
        "missing_root" => ImportPause::MissingRoot {
            ws_index,
            workspace: ImportWorkspace::read(p.get("workspace")),
        },
        "not_a_directory" => ImportPause::NotADirectory {
            ws_index,
            workspace: ImportWorkspace::read(p.get("workspace")),
            root_path: text(p, "rootPath"),
        },
        "id_collision" => ImportPause::IdCollision {
            ws_index,
            incoming: ImportWorkspace::read(p.get("incoming")),
            existing: ImportWorkspace::read(p.get("existing")),
        },
        "path_collision" => ImportPause::PathCollision {
            ws_index,
            incoming: ImportWorkspace::read(p.get("incoming")),
            existing: ImportWorkspace::read(p.get("existing")),
        },
        _ => return None,
    })
}

impl ImportProgress {
    /// The route's answer as a progress; `None` for a shape the dialog
    /// can't show.
    pub fn read(v: &Value) -> Option<Self> {
        let import_id = text(v, "importId");
        let log = read_log(v);
        Some(match v.get("state").and_then(Value::as_str)? {
            "paused" => ImportProgress::Paused {
                import_id,
                pause: read_pause(v.get("pause")?)?,
                processed: int(v, "processed"),
                total: int(v, "total"),
                log,
                nothing_written: v.get("nothingWritten") == Some(&Value::Bool(true)),
            },
            "done" => ImportProgress::Done {
                import_id,
                processed: int(v, "processed"),
                total: int(v, "total"),
                log,
            },
            "error" => ImportProgress::Error {
                import_id,
                error: text(v, "error"),
                log,
            },
            _ => return None,
        })
    }

    pub fn import_id(&self) -> &str {
        match self {
            ImportProgress::Paused { import_id, .. }
            | ImportProgress::Done { import_id, .. }
            | ImportProgress::Error { import_id, .. } => import_id,
        }
    }

    pub fn log(&self) -> &[ImportLogEntry] {
        match self {
            ImportProgress::Paused { log, .. }
            | ImportProgress::Done { log, .. }
            | ImportProgress::Error { log, .. } => log,
        }
    }

    /// The dialog's title and subtitle (`Overlay`'s, ImportHealDialog.tsx).
    pub fn title(&self) -> (&'static str, Option<String>) {
        match self {
            ImportProgress::Paused {
                processed, total, ..
            } => (
                "Import paused — needs your input",
                Some(format!("Imported {processed} of {total} workspaces")),
            ),
            ImportProgress::Done {
                processed, total, ..
            } => (
                "Import complete",
                Some(format!("{processed} of {total} workspaces")),
            ),
            ImportProgress::Error { .. } => ("Import failed", None),
        }
    }
}

/// `countActions(log)` (ImportHealDialog.tsx): created, updated, healed,
/// renamed, skipped.
pub fn count_actions(log: &[ImportLogEntry]) -> [(&'static str, usize); 5] {
    let mut out = [
        ("created", 0),
        ("updated", 0),
        ("healed", 0),
        ("renamed", 0),
        ("skipped", 0),
    ];
    for e in log {
        if let Some(slot) = out.iter_mut().find(|(k, _)| *k == e.action) {
            slot.1 += 1;
        }
    }
    out
}

/// The done view's summary line: "1 created · 0 updated · …".
pub fn counts_line(log: &[ImportLogEntry]) -> String {
    count_actions(log)
        .iter()
        .map(|(k, n)| format!("{n} {k}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// An audit line's text: the workspace id, then ` — note` when there is one.
pub fn log_line(e: &ImportLogEntry) -> String {
    match &e.note {
        Some(note) => format!("{} — {note}", e.workspace_id),
        None => e.workspace_id.clone(),
    }
}
