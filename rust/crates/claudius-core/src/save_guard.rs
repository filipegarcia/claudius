//! What the editors were last given, so that a save can't silently undo what
//! changed on disk since (GF368, GF984). Not in the TS, where only auto
//! memory checks (`expectedModifiedMs`).
//!
//! The web pages send nothing about the text they opened, so the server
//! remembers the state of each file it last answered with ([`opened`]) and
//! compares it with the disk right before the save ([`check`]). A client
//! that sends `baseHash`, the [`text_hash`] of the text it opened, is checked
//! against that instead, which also holds with several windows open. A file
//! nobody opened since the server started saves as before.
//!
//! A refused save changes nothing. The next one goes through if the disk is
//! still as it was then: that is how a page without an "Overwrite" button
//! replaces the file.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use serde_json::{Map, Value};

use crate::auto_memory::Refusal;
use crate::node_path;
use crate::reminders::sha256_hex;
use crate::settings;
use crate::settings_patch::{self, Clash, SettingsPatch};
use crate::text_encoding::{self, Editable};

/// The 409 for a file whose text changed since it was opened.
pub const CHANGED: &str = "This file changed on disk since it was opened, so nothing was saved. Reload to see the new version (your unsaved edits will be discarded), or save again to replace it.";
/// The 409 for a file that was there when it was opened, and isn't now.
pub const DELETED: &str = "This file was deleted since it was opened, so nothing was saved. Save again to create it anew.";
/// The 409 for a file that appeared after the editor found none.
pub const APPEARED: &str = "This file was created on disk since this page was opened, so nothing was saved. Reload to see it (your unsaved edits will be discarded), or save again to replace it.";

/// Files remembered at most; the longest unused go first.
const KEPT: usize = 4096;

/// The SHA-256 of a file's text as the GET answered it, in hex.
pub fn text_hash(text: &str) -> String {
    sha256_hex(text.as_bytes())
}

#[derive(Clone, Default)]
struct Opened {
    /// The text's hash; empty for a file that wasn't there.
    state: String,
    /// The last refused save: the base it was checked against, and what was
    /// on disk then.
    refused: Option<(String, String)>,
    used: u64,
}

#[derive(Default)]
struct Store {
    files: HashMap<String, Opened>,
    clock: u64,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Default::default);

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    fn put(&mut self, key: &str, mut entry: Opened) {
        self.clock += 1;
        entry.used = self.clock;
        self.files.insert(key.to_owned(), entry);
        if self.files.len() > KEPT {
            let mut used: Vec<u64> = self.files.values().map(|f| f.used).collect();
            used.sort_unstable();
            let floor = used[used.len() - KEPT / 2];
            self.files.retain(|_, f| f.used >= floor);
        }
    }
}

fn hash_of(text: Option<&str>) -> String {
    text.map(text_hash).unwrap_or_default()
}

/// A page was answered with this file (`None`: it isn't there), or saved it.
/// `key` is the page's kind and the file's path (`files:/a/b`), as each page
/// holds its own copy.
pub fn opened(key: &str, text: Option<&str>) {
    let state = hash_of(text);
    store().put(
        key,
        Opened {
            state,
            ..Opened::default()
        },
    );
}

/// [`opened`] after a save of `text` in `encoding`: as the next read gives it,
/// which for a text that starts with U+FEFF is without it.
pub fn saved(key: &str, text: &str, encoding: Editable) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes = text_encoding::encode_text(&units, encoding);
    let read = text_encoding::content(&bytes, text_encoding::detect(&bytes));
    opened(key, Some(&read));
}

/// The file or folder was deleted or renamed through Claudius.
pub fn forget(key: &str) {
    let below = format!("{key}/");
    store()
        .files
        .retain(|k, _| k != key && !k.starts_with(&below));
}

/// Whether `next` may replace what is on disk now. `base` is the client's
/// `baseHash` (empty: there was no file).
pub fn check(
    key: &str,
    current: Option<&str>,
    next: &str,
    base: Option<&str>,
) -> Result<(), Refusal> {
    // Nothing is lost by saving what is already there.
    if current == Some(next) {
        return Ok(());
    }
    let now = hash_of(current);
    let mut store = store();
    let known = store.files.get(key).cloned();
    let Some(base) = base
        .map(str::to_owned)
        .or_else(|| known.as_ref().map(|k| k.state.clone()))
    else {
        return Ok(());
    };
    if base == now {
        return Ok(());
    }
    let refused = Some((base.clone(), now.clone()));
    if known.as_ref().is_some_and(|k| k.refused == refused) {
        return Ok(());
    }
    let message = match (base.is_empty(), now.is_empty()) {
        (true, _) => APPEARED,
        (_, true) => DELETED,
        _ => CHANGED,
    };
    store.put(
        key,
        Opened {
            state: known.map_or(base, |k| k.state),
            refused,
            used: 0,
        },
    );
    Err(Refusal::with_code(409, message, "stale"))
}

/// [`check`] with the read of the file as it went. One that can't be read is
/// neither changed nor deleted: the save goes on, and fails with the reason.
pub fn check_file(
    key: &str,
    read: std::io::Result<Vec<u8>>,
    next: &str,
    base: Option<&str>,
) -> Result<(), Refusal> {
    match read {
        Ok(bytes) => check(key, Some(&String::from_utf8_lossy(&bytes)), next, base),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => check(key, None, next, base),
        Err(_) => Ok(()),
    }
}

// ---- settings files --------------------------------------------------------

/// A settings file as the pages last read it.
#[derive(Default)]
struct ReadSettings {
    value: Map<String, Value>,
    /// The last refused save, and the file it met.
    refused: Option<(SettingsPatch, Value)>,
}

static SETTINGS: LazyLock<Mutex<HashMap<String, ReadSettings>>> = LazyLock::new(Default::default);

/// `GET /api/settings/full` answered with this file (a twin).
pub fn settings_opened(path: &str, value: &Value) {
    let mut files = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
    // Three files a workspace.
    if files.len() > 300 {
        files.clear();
    }
    files.insert(
        path.to_owned(),
        ReadSettings {
            value: settings::spread_twin(value),
            refused: None,
        },
    );
}

/// `patch` applied to the file's `current` value, keeping what changed there
/// since the page read it (GF984): by the patch's own `base`, else by the
/// last answer. Without either it is the TS's
/// [`settings_patch::apply_settings_patch`]. The 409 goes away when the same
/// save is sent again: then the page's value wins, for that entry only.
pub fn merge_settings(
    path: &str,
    current: &Value,
    patch: &SettingsPatch,
) -> Result<Map<String, Value>, Refusal> {
    let mut files = SETTINGS.lock().unwrap_or_else(PoisonError::into_inner);
    let known = files.get(path);
    let Some(base) = patch.base.as_ref().or(known.map(|k| &k.value)) else {
        return Ok(settings_patch::apply_settings_patch(current, patch));
    };
    let again = known
        .and_then(|k| k.refused.as_ref())
        .is_some_and(|(p, c)| p == patch && c == current);
    let clash = match (again, &patch.base) {
        (true, _) => Clash::Replace,
        (false, Some(_)) => Clash::Refuse,
        (false, None) => Clash::RefuseLists,
    };
    let merged = settings_patch::merge_settings_patch(current, patch, base, clash);
    match merged {
        Ok(next) => {
            // The page goes on from what it sent, not from the merge.
            if let Some(k) = files.get_mut(path) {
                let read = Value::Object(std::mem::take(&mut k.value));
                k.value = settings_patch::apply_settings_patch(&read, patch);
                k.refused = None;
            }
            Ok(next)
        }
        Err(key) => {
            let refused = Some((patch.clone(), current.clone()));
            files.entry(path.to_owned()).or_default().refused = refused;
            Err(Refusal::with_code(
                409,
                format!(
                    "\"{key}\" changed in {path} since this page was opened, so nothing was saved. Reload to see the new value (your unsaved edits will be discarded), or save again to replace it."
                ),
                "stale",
            ))
        }
    }
}

// ---- the project's folder --------------------------------------------------

/// Why nothing may be saved under `root`: the project's folder is gone
/// (renamed or deleted outside Claudius), and making it again would leave a
/// folder with only that file in it (GF896). The chat's own message.
pub fn folder_gone(root: &str) -> Option<String> {
    match std::fs::metadata(node_path::resolve(&[root])) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(format!(
            "Workspace folder `{root}` doesn't exist. The folder was moved or deleted \u{2014} recreate it, or remove this workspace from the sidebar and re-add the real path."
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_is_checked_against_what_was_opened() {
        let code = |r: Result<(), Refusal>| r.err().map(|r| r.error);
        // Nobody opened it.
        assert_eq!(code(check("t:/a", Some("x"), "y", None)), None);
        opened("t:/a", Some("one"));
        assert_eq!(code(check("t:/a", Some("one"), "two", None)), None);
        assert_eq!(code(check("t:/a", None, "two", None)), Some(DELETED.into()));
        // Changed again: the refusal of the state before doesn't count.
        let changed = || code(check("t:/a", Some("theirs"), "two", None));
        assert_eq!(changed(), Some(CHANGED.into()));
        assert_eq!(changed(), None);
        // What is saved is there already.
        assert_eq!(code(check("t:/a", Some("two"), "two", None)), None);
        opened("t:/b/c", None);
        let made = || code(check("t:/b/c", Some("x"), "y", None));
        assert_eq!(made(), Some(APPEARED.into()));
        forget("t:/b");
        assert_eq!(made(), None);
        // A read that failed says nothing about the file.
        opened("t:/d", Some("one"));
        let failed = || Err(std::io::ErrorKind::PermissionDenied.into());
        assert_eq!(code(check_file("t:/d", failed(), "two", None)), None);
    }
}
