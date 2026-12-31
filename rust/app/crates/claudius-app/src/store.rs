//! The app's `localStorage` (U04b): string keys to string values in one
//! JSON file, `~/.claude/.claudius/native-app/local-storage.json`
//! ([`default_path`]). The shell keeps what the React app keeps there under
//! the same keys and in the same value shapes:
//!
//! - `claudius.focusMode` (`useFocusMode.ts`): `off`, `focus` or `zen`
//!   (`1` from an older build reads as focus; anything else, off).
//! - `claudius.tabPlacement` (`useTabPlacement.ts`): `left` or `right`;
//!   absent (or anything else) is the top.
//! - `claudius.workspace.lastPath` (`workspace-route-memory.ts`): a JSON
//!   object from workspace id to the last pathname under it, without the
//!   `/<id>` prefix (`""` for the chat, `"/git"`).
//! - `claudius.sidebar.hidden` (`useSidebarHidden.ts`): `1` while Toggle
//!   Sidebar has the left navigation rail hidden; shown removes it.
//! - `claudius.zoomLevel` (native, U18a1): the View menu's zoom level
//!   ([`crate::zoom`]), which Electron keeps in the profile's Preferences
//!   rather than in `localStorage`; absent at the default, 0.
//!
//! Like `localStorage`, a failed read or write is swallowed: a missing or
//! unreadable file is an empty store, and a write that fails leaves the
//! value in memory only, for the next write to try again. Each write
//! replaces the file (a temp file, then a rename), but only this store's own
//! change is new in it: the rest is what the file holds, as a pop-out window
//! and another running app each keep a store over the same file (GF522).

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::nav::FocusLevel;
use crate::route::{Route, WorkspacePage};

pub const FOCUS_KEY: &str = "claudius.focusMode";
pub const LAST_PATH_KEY: &str = "claudius.workspace.lastPath";
pub const TAB_PLACEMENT_KEY: &str = "claudius.tabPlacement";
pub const SIDEBAR_HIDDEN_KEY: &str = "claudius.sidebar.hidden";
pub const SPLIT_SESSION_KEY_PREFIX: &str = crate::split_view::SPLIT_SESSION_KEY_PREFIX;
pub const SPLIT_RATIO_KEY: &str = crate::split_view::SPLIT_RATIO_KEY;
pub const ACTIVITY_PANEL_COLLAPSED_KEY: &str = claudius_panels::rail::ACTIVITY_PANEL_COLLAPSED_KEY;
pub const WHATS_NEW_LAST_SEEN_KEY: &str = claudius_release_notes::LAST_SEEN_KEY;
pub const WHATS_NEW_PREVIOUS_SEEN_KEY: &str = claudius_release_notes::PREVIOUS_SEEN_KEY;
pub const ZOOM_LEVEL_KEY: &str = crate::zoom::STORAGE_KEY;

/// Where the app keeps its store: under Claudius's own state root.
pub fn default_path() -> PathBuf {
    claudius_core::paths::claudius_root()
        .join("native-app")
        .join("local-storage.json")
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct LocalStore {
    path: Option<PathBuf>,
    items: IndexMap<String, String>,
    /// The keys changed since the last write that landed.
    unsaved: Vec<String>,
}

/// The file's items, `None` when it can't be read or isn't an object.
fn read_items(path: &Path) -> Option<IndexMap<String, String>> {
    let text = std::fs::read_to_string(path).ok()?;
    let map = serde_json::from_str::<Map<String, Value>>(&text).ok()?;
    Some(
        map.into_iter()
            .filter_map(|(k, v)| match v {
                Value::String(s) => Some((k, s)),
                _ => None,
            })
            .collect(),
    )
}

impl LocalStore {
    /// A store that lives as long as the process (tests, the fixture).
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// The store in `path` (read now; an absent or bad file is empty).
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let items = read_items(&path).unwrap_or_default();
        LocalStore {
            path: Some(path),
            items,
            unsaved: Vec::new(),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// `getItem`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.items.get(key).map(String::as_str)
    }

    /// `setItem`: kept, and written to the file.
    pub fn set(&mut self, key: &str, value: &str) {
        if self.get(key) == Some(value) {
            return;
        }
        self.items.insert(key.to_owned(), value.to_owned());
        self.flush(key);
    }

    /// `removeItem`.
    pub fn remove(&mut self, key: &str) {
        if self.items.shift_remove(key).is_some() {
            self.flush(key);
        }
    }

    /// Writes the change of `key` over what the file holds now; a file that
    /// is gone or can't be read is written whole from memory.
    fn flush(&mut self, key: &str) {
        let Some(path) = &self.path else {
            return;
        };
        if !self.unsaved.iter().any(|k| k == key) {
            self.unsaved.push(key.to_owned());
        }
        let items = match read_items(path) {
            Some(mut items) => {
                for key in &self.unsaved {
                    match self.items.get(key) {
                        Some(v) => {
                            items.insert(key.clone(), v.clone());
                        }
                        None => {
                            items.shift_remove(key);
                        }
                    }
                }
                items
            }
            None => self.items.clone(),
        };
        let map: Map<String, Value> = items
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        let Ok(text) = serde_json::to_string_pretty(&Value::Object(map)) else {
            return;
        };
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, path)
        };
        if write().is_ok() {
            self.unsaved.clear();
        }
    }

    // ---- focus mode -------------------------------------------------------

    /// `readSnapshot()`.
    pub fn focus(&self) -> FocusLevel {
        match self.get(FOCUS_KEY) {
            Some("zen") => FocusLevel::Zen,
            Some("focus" | "1") => FocusLevel::Focus,
            _ => FocusLevel::Off,
        }
    }

    /// `write(level)`.
    pub fn set_focus(&mut self, level: FocusLevel) {
        self.set(FOCUS_KEY, level.as_str());
    }

    // ---- tab placement --------------------------------------------------

    /// `readSnapshot()` (`useTabPlacement.ts`).
    pub fn tab_placement(&self) -> crate::tabs::TabPlacement {
        crate::tabs::TabPlacement::parse(self.get(TAB_PLACEMENT_KEY))
    }

    /// `setPlacement(next)`: the default removes the key.
    pub fn set_tab_placement(&mut self, placement: crate::tabs::TabPlacement) {
        if placement == crate::tabs::TabPlacement::Top {
            self.remove(TAB_PLACEMENT_KEY);
        } else {
            self.set(TAB_PLACEMENT_KEY, placement.as_str());
        }
    }

    // ---- toggle sidebar (U18a2) -------------------------------------------

    /// `readSnapshot()` (`useSidebarHidden.ts`): only `1` is hidden.
    pub fn sidebar_hidden(&self) -> bool {
        self.get(SIDEBAR_HIDDEN_KEY) == Some("1")
    }

    /// `setSidebarHidden(hidden)`: shown removes the key.
    pub fn set_sidebar_hidden(&mut self, hidden: bool) {
        if hidden {
            self.set(SIDEBAR_HIDDEN_KEY, "1");
        } else {
            self.remove(SIDEBAR_HIDDEN_KEY);
        }
    }

    // ---- activity panel collapsed -----------------------------------------

    /// `readSnapshot()` (`useActivityPanelCollapsed.ts`).
    pub fn activity_panel_collapsed(&self) -> bool {
        self.get(ACTIVITY_PANEL_COLLAPSED_KEY) == Some("1")
    }

    /// `setCollapsed(next)`: expanded removes the key.
    pub fn set_activity_panel_collapsed(&mut self, collapsed: bool) {
        if collapsed {
            self.set(ACTIVITY_PANEL_COLLAPSED_KEY, "1");
        } else {
            self.remove(ACTIVITY_PANEL_COLLAPSED_KEY);
        }
    }

    // ---- split view (U40) -------------------------------------------------

    /// `readSplitSession(contextId)` (`lib/client/split-view.ts`).
    pub fn split_session(&self, context_id: &str) -> Option<String> {
        if context_id.is_empty() {
            return None;
        }
        let key = crate::split_view::split_session_key(context_id);
        self.get(&key)
            .filter(|v| !v.trim().is_empty())
            .map(str::to_owned)
    }

    /// `setSplitId(id)` (`lib/client/split-view.ts`): `None` removes the key.
    pub fn set_split_session(&mut self, context_id: &str, session_id: Option<&str>) {
        if context_id.is_empty() {
            return;
        }
        let key = crate::split_view::split_session_key(context_id);
        match session_id {
            Some(id) if !id.trim().is_empty() => self.set(&key, id),
            _ => self.remove(&key),
        }
    }

    /// `readRatio()` (`lib/client/split-view.ts`): clamped into `[0.2, 0.8]`,
    /// defaulting to `0.5`.
    pub fn split_ratio(&self) -> f64 {
        match self.get(SPLIT_RATIO_KEY) {
            None => crate::split_view::SPLIT_RATIO_DEFAULT,
            Some(raw) => raw
                .trim()
                .parse::<f64>()
                .map(crate::split_view::clamp_split_ratio)
                .unwrap_or(crate::split_view::SPLIT_RATIO_DEFAULT),
        }
    }

    /// `setRatio(next)` (`lib/client/split-view.ts`): clamped and stored.
    pub fn set_split_ratio(&mut self, ratio: f64) {
        let clamped = crate::split_view::clamp_split_ratio(ratio);
        self.set(SPLIT_RATIO_KEY, &clamped.to_string());
    }

    // ---- what's new last-seen version -------------------------------------

    /// `readLastSeenVersion()` (`lib/client/whats-new.ts`): the stored version
    /// when it matches `isVersion`, else `None`.
    pub fn whats_new_last_seen(&self) -> Option<String> {
        claudius_release_notes::whats_new::read_last_seen_version(self.get(WHATS_NEW_LAST_SEEN_KEY))
    }

    /// `readPreviousSeenVersion()` (CC 2.1.345, `lib/client/whats-new.ts`):
    /// the version before the user's most recent update, when valid.
    pub fn whats_new_previous_seen(&self) -> Option<String> {
        claudius_release_notes::whats_new::read_previous_seen_version(
            self.get(WHATS_NEW_PREVIOUS_SEEN_KEY),
        )
    }

    /// `rememberSeenVersion(version)` (`lib/client/whats-new.ts`): records
    /// `version` as seen, never moving backwards (`laterVersion`); an upgrade
    /// also persists the version it moved from as `previousSeen`.
    pub fn remember_whats_new_seen(&mut self, version: &str) {
        let next = claudius_release_notes::whats_new::next_seen_versions(
            self.get(WHATS_NEW_LAST_SEEN_KEY),
            self.get(WHATS_NEW_PREVIOUS_SEEN_KEY),
            version,
        );
        self.set(WHATS_NEW_LAST_SEEN_KEY, &next.last_seen);
        if let Some(prev) = next.previous_seen {
            self.set(WHATS_NEW_PREVIOUS_SEEN_KEY, &prev);
        }
    }

    // ---- route memory -----------------------------------------------------

    /// `readMap()`: the stored object, or `{}` (absent, not JSON, or not an
    /// object).
    fn last_paths(&self) -> Map<String, Value> {
        self.get(LAST_PATH_KEY)
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            .and_then(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// `getLastPath(id)`: the full pathname, or `None`. A value already
    /// carrying the `/<id>` prefix (an older build's) is taken as is.
    pub fn last_path(&self, workspace_id: &str) -> Option<String> {
        let map = self.last_paths();
        let v = map.get(workspace_id)?.as_str()?;
        if v.starts_with(&format!("/{workspace_id}")) {
            return Some(v.to_owned());
        }
        if !v.starts_with('/') && !v.is_empty() {
            return None;
        }
        Some(format!("/{workspace_id}{v}"))
    }

    /// `setLastPath(id, pathname)`: only a workspace-scoped `/wks_<hex>…`
    /// pathname is kept, without its prefix; an unchanged value isn't
    /// written again.
    pub fn set_last_path(&mut self, workspace_id: &str, pathname: &str) {
        if !pathname.starts_with('/') || !is_workspace_scoped_path(pathname) {
            return;
        }
        let Some(inner) = strip_prefix(pathname) else {
            return;
        };
        let mut map = self.last_paths();
        if map.get(workspace_id).and_then(Value::as_str) == Some(inner) {
            return;
        }
        map.insert(workspace_id.to_owned(), Value::String(inner.to_owned()));
        if let Ok(text) = serde_json::to_string(&Value::Object(map)) {
            self.set(LAST_PATH_KEY, &text);
        }
    }

    /// Every remembered page, as the shell's route memory holds it (the
    /// pathname's page; a path no page has is skipped).
    pub fn remembered_pages(&self) -> Vec<(String, WorkspacePage)> {
        self.last_paths()
            .keys()
            .filter_map(|id| {
                let path = self.last_path(id)?;
                match Route::parse(&path)? {
                    Route::Workspace { id: at, page } if at == *id => {
                        Some((id.clone(), page.without_query()))
                    }
                    _ => None,
                }
            })
            .collect()
    }
}

/// `isWorkspaceScopedPath`.
pub fn is_workspace_scoped_path(pathname: &str) -> bool {
    ![
        "/community",
        "/plugins",
        "/settings",
        "/usage",
        "/customize",
        "/doctor",
        "/release-notes",
        "/changelog",
        "/updater",
    ]
    .iter()
    .any(|p| pathname.starts_with(p))
}

/// `stripPrefix`: what follows `/wks_<hex>` (`/^\/wks_[a-f0-9]+(\/.*)?$/`).
fn strip_prefix(pathname: &str) -> Option<&str> {
    let rest = pathname.strip_prefix("/wks_")?;
    let hex = rest
        .bytes()
        .take_while(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
        .count();
    if hex == 0 {
        return None;
    }
    let tail = &rest[hex..];
    // `(\/.*)?$`: nothing, or a slash and anything without a line break
    // (`.` stops at one, and `$` has no `m` flag).
    if tail.is_empty()
        || (tail.starts_with('/') && !tail.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
    {
        Some(tail)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = "wks_3f2a9c81d0e4";

    #[test]
    fn focus_reads_as_use_focus_mode() {
        let mut s = LocalStore::in_memory();
        assert_eq!(s.focus(), FocusLevel::Off);
        for (raw, level) in [
            ("zen", FocusLevel::Zen),
            ("focus", FocusLevel::Focus),
            ("1", FocusLevel::Focus),
            ("off", FocusLevel::Off),
            ("ZEN", FocusLevel::Off),
            ("", FocusLevel::Off),
        ] {
            s.set(FOCUS_KEY, raw);
            assert_eq!(s.focus(), level, "{raw:?}");
        }
        s.set_focus(FocusLevel::Zen);
        assert_eq!(s.get(FOCUS_KEY), Some("zen"));
    }

    #[test]
    fn route_memory_is_workspace_route_memory() {
        let mut s = LocalStore::in_memory();
        assert_eq!(s.last_path(W), None);
        s.set_last_path(W, &format!("/{W}/git"));
        assert_eq!(s.get(LAST_PATH_KEY), Some(r#"{"wks_3f2a9c81d0e4":"/git"}"#));
        assert_eq!(s.last_path(W).as_deref(), Some("/wks_3f2a9c81d0e4/git"));
        s.set_last_path(W, &format!("/{W}"));
        assert_eq!(s.last_path(W).as_deref(), Some("/wks_3f2a9c81d0e4"));
        // Not scoped, not a workspace path, or relative: ignored.
        assert!(!is_workspace_scoped_path("/changelog"));
        for p in [
            "/settings",
            "/release-notes",
            "/changelog",
            "/git",
            "git",
            "/wks_/x",
            "/wks_XYZ/x",
            "/wks_3f2ax",
        ] {
            s.set_last_path(W, p);
            assert_eq!(s.last_path(W).as_deref(), Some("/wks_3f2a9c81d0e4"), "{p}");
        }
        // Older values: a full path stays, a relative one is dropped.
        s.set(
            LAST_PATH_KEY,
            r#"{"wks_3f2a9c81d0e4":"/wks_3f2a9c81d0e4/files","b":"git","c":7}"#,
        );
        assert_eq!(s.last_path(W).as_deref(), Some("/wks_3f2a9c81d0e4/files"));
        assert_eq!(s.last_path("b"), None);
        assert_eq!(s.last_path("c"), None);
        // A map that isn't one reads as empty.
        s.set(LAST_PATH_KEY, "[1]");
        assert_eq!(s.last_path(W), None);
        s.set(LAST_PATH_KEY, "{");
        assert_eq!(s.last_path(W), None);
    }

    #[test]
    fn remembered_pages_parse() {
        let mut s = LocalStore::in_memory();
        s.set_last_path(W, &format!("/{W}/git"));
        s.set_last_path("wks_7b41e05c92aa", "/wks_7b41e05c92aa");
        s.set_last_path("wks_c09d4e7f1b36", "/wks_c09d4e7f1b36/nope/nope");
        // An older full path under another id that only shares the prefix.
        let mut raw: serde_json::Map<String, Value> =
            serde_json::from_str(s.get(LAST_PATH_KEY).unwrap()).unwrap();
        raw.insert(
            "wks_0123456789ab".into(),
            Value::String("/wks_0123456789abcd/git".into()),
        );
        s.set(LAST_PATH_KEY, &Value::Object(raw).to_string());
        assert_eq!(
            s.remembered_pages(),
            vec![
                (W.to_owned(), WorkspacePage::Git),
                (
                    "wks_7b41e05c92aa".to_owned(),
                    WorkspacePage::Chat { session: None }
                ),
            ]
        );
    }

    #[test]
    fn the_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("local-storage.json");
        let mut s = LocalStore::open(&path);
        assert_eq!(s.get(FOCUS_KEY), None);
        s.set_focus(FocusLevel::Focus);
        s.set_last_path(W, &format!("/{W}/memory"));
        let again = LocalStore::open(&path);
        assert_eq!(again, s);
        assert_eq!(again.focus(), FocusLevel::Focus);
        // A bad file is an empty store; a non-string value is dropped.
        std::fs::write(&path, "nope").unwrap();
        assert_eq!(LocalStore::open(&path).get(FOCUS_KEY), None);
        std::fs::write(&path, r#"{"a":"1","b":2}"#).unwrap();
        let s = LocalStore::open(&path);
        assert_eq!((s.get("a"), s.get("b")), (Some("1"), None));
    }

    /// GF522: the main window's store and two pop-outs' copies of it.
    #[test]
    fn stores_over_one_file_keep_each_other_s_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local-storage.json");
        let mut main = LocalStore::open(&path);
        main.set("claudius.theme", "dark");
        main.set("gone", "1");
        let (mut a, mut b) = (main.clone(), main.clone());
        main.set("claudius.theme", "paper");
        main.remove("gone");
        a.set("height", "300");
        b.set("other", "x");
        let read = LocalStore::open(&path);
        assert_eq!(read.get("claudius.theme"), Some("paper"));
        assert_eq!(read.get("gone"), None);
        assert_eq!(read.get("height"), Some("300"));
        assert_eq!(read.get("other"), Some("x"));
        // An unreadable file is written whole.
        std::fs::write(&path, "nope").unwrap();
        main.set("k", "v");
        let read = LocalStore::open(&path);
        assert_eq!(read.get("claudius.theme"), Some("paper"));
        assert_eq!(read.get("k"), Some("v"));
    }

    #[test]
    fn whats_new_last_seen_validates_and_never_moves_backwards() {
        let mut s = LocalStore::in_memory();
        assert_eq!(s.whats_new_last_seen(), None);
        s.set(WHATS_NEW_LAST_SEEN_KEY, "not-a-version");
        assert_eq!(s.whats_new_last_seen(), None);
        s.remember_whats_new_seen("0.3.325.0");
        assert_eq!(s.whats_new_last_seen().as_deref(), Some("0.3.325.0"));
        // Older version does not overwrite newer.
        s.remember_whats_new_seen("0.3.320.0");
        assert_eq!(s.whats_new_last_seen().as_deref(), Some("0.3.325.0"));
        assert_eq!(s.whats_new_previous_seen(), None);
        // Newer version advances and records previous_seen (CC 2.1.345).
        s.remember_whats_new_seen("0.3.327.0");
        assert_eq!(s.whats_new_last_seen().as_deref(), Some("0.3.327.0"));
        assert_eq!(s.whats_new_previous_seen().as_deref(), Some("0.3.325.0"));
        // Re-recording the same version preserves previous_seen.
        s.remember_whats_new_seen("0.3.327.0");
        assert_eq!(s.whats_new_last_seen().as_deref(), Some("0.3.327.0"));
        assert_eq!(s.whats_new_previous_seen().as_deref(), Some("0.3.325.0"));
    }
}
