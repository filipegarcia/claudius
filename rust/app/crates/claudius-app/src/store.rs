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
//! and another running app each keep a store over the same file (GF522). A
//! file whose read failed isn't written, and a damaged one is kept beside the
//! new one (GF780). A thread of its own writes ([`writer`], GP29); the quit waits for it
//! ([`flush`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::nav::FocusLevel;
use crate::route::{Route, WorkspacePage};

mod writer;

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

/// How long opening a file waits for the changes another store made to it.
const OPEN_WAIT: Duration = Duration::from_secs(5);

/// Waits until every store's changes are on disk, up to `limit`: for the
/// quit. Whether they were in time.
pub fn flush(limit: Duration) -> bool {
    writer::wait(None, limit)
}

/// Where the app keeps its store: under Claudius's own state root.
pub fn default_path() -> PathBuf {
    claudius_core::paths::claudius_root()
        .join("native-app")
        .join("local-storage.json")
}

/// Where it is kept for another computer's server (GF454): what is saved for
/// one server isn't another's.
pub fn path_for(server: &str) -> PathBuf {
    let name = format!("local-storage-{}.json", crate::remote::file_key(server));
    default_path().with_file_name(name)
}

/// What is about this computer's screen and keyboard, not about a server's
/// workspaces, accounts or community: a server used for the first time
/// starts with it.
const ABOUT_THE_APP: [&str; 21] = [
    FOCUS_KEY,
    TAB_PLACEMENT_KEY,
    SIDEBAR_HIDDEN_KEY,
    SPLIT_RATIO_KEY,
    ACTIVITY_PANEL_COLLAPSED_KEY,
    WHATS_NEW_LAST_SEEN_KEY,
    WHATS_NEW_PREVIOUS_SEEN_KEY,
    ZOOM_LEVEL_KEY,
    crate::shell::THEME_KEY,
    crate::shell::CHAT_COL_KEY,
    crate::shell::CHAT_TEXT_KEY,
    crate::shell::RATE_LIMIT_KEY,
    crate::chat_banners::CONTEXT_WARNING_KEY,
    crate::chat_banners::RESUME_SUMMARY_KEY,
    crate::shortcuts::STORAGE_KEY,
    crate::card_host::SHOW_PREVIEWS_KEY,
    crate::card_host::EDITOR_KEY,
    crate::link_target::STORAGE_KEY,
    claudius_composer::resize::STORAGE_KEY,
    claudius_panels::goal::GOAL_HIDDEN_KEY,
    claudius_panels::usage::PLAN_USAGE_COLLAPSED_KEY,
];

#[derive(Debug, Default, Clone, PartialEq)]
pub struct LocalStore {
    path: Option<PathBuf>,
    items: writer::Items,
}

/// The file's texts, none when it can't be read or isn't an object.
fn read_items(path: &Path) -> writer::Items {
    writer::read(path)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, v)| match v {
            Value::String(s) => Some((k, s)),
            _ => None,
        })
        .collect()
}

impl LocalStore {
    /// A store that lives as long as the process (tests, the fixture).
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// The store in `path` (read now; an absent or bad file is empty).
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        writer::wait(Some(&path), OPEN_WAIT);
        let items = read_items(&path);
        LocalStore {
            path: Some(path),
            items,
        }
    }

    /// The store in `path`; while there is none, a new one that starts with
    /// what the store in `app` holds about the app.
    pub fn open_for_server(path: impl Into<PathBuf>, app: &Path) -> Self {
        let path = path.into();
        let first = matches!(writer::read(&path), Err(writer::Unread::Missing));
        let mut store = Self::open(path);
        if first {
            for (key, value) in read_items(app) {
                if ABOUT_THE_APP.contains(&key.as_str()) {
                    store.set(&key, &value);
                }
            }
        }
        store
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// `getItem`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.items.get(key).map(String::as_str)
    }

    /// `setItem`: kept, and soon in the file.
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

    /// Has the change of `key` written over what the file holds then, off
    /// this thread ([`writer`]).
    fn flush(&self, key: &str) {
        if let Some(path) = &self.path {
            writer::change(path, key, self.get(key), || self.items.clone());
        }
    }

    /// How often this store's file was written in this process.
    #[doc(hidden)]
    pub fn file_writes(&self) -> u64 {
        self.path.as_deref().map_or(0, writer::writes)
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
        assert!(flush(Duration::from_secs(5)));
        // A file that is gone is written whole.
        std::fs::remove_file(&path).unwrap();
        main.set("k", "v");
        let read = LocalStore::open(&path);
        assert_eq!(read.get("claudius.theme"), Some("paper"));
        assert_eq!(read.get("k"), Some("v"));
    }

    /// GF454: what one server was told (the community's consent, the last
    /// page) isn't another's; how the app looks is taken along once.
    #[test]
    fn a_server_s_store_is_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("local-storage.json");
        let mut here = LocalStore::open(&local);
        here.set("claudius.theme", "paper");
        here.set("claudius.community.consent", "yes");
        here.set("claudius.community.nick", "ada");
        here.set_last_path("wks_1", "/wks_1/git");
        assert!(flush(Duration::from_secs(5)));
        let server = dir.path().join("local-storage-a.json");
        let mut a = LocalStore::open_for_server(&server, &local);
        assert_eq!(a.get("claudius.theme"), Some("paper"));
        assert_eq!(a.items.len(), 1, "{:?}", a.items);
        a.set("claudius.theme", "dark");
        a.set("claudius.community.consent", "yes");
        assert!(flush(Duration::from_secs(5)));
        let again = LocalStore::open_for_server(&server, &local);
        assert_eq!(again.get("claudius.theme"), Some("dark"));
        assert_eq!(again.get("claudius.community.consent"), Some("yes"));
        let b = LocalStore::open_for_server(dir.path().join("local-storage-b.json"), &local);
        assert_eq!(b.get("claudius.community.consent"), None);
        assert_eq!(
            LocalStore::open(&local).get("claudius.theme"),
            Some("paper")
        );
        assert_ne!(path_for("http://a:3000"), path_for("http://b:3000"));
        assert_eq!(default_path().parent(), path_for("http://a:3000").parent());
    }

    /// GF780: what a cut file held isn't lost with the next change.
    #[test]
    fn a_damaged_file_is_kept_beside_the_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local-storage.json");
        for (n, cut) in [&br#"{"claudius.theme":"pap"#[..], b"{\"a\":\"\xff\"}"]
            .into_iter()
            .enumerate()
        {
            std::fs::write(&path, cut).unwrap();
            let mut s = LocalStore::open(&path);
            s.set("k", "v");
            s.remove("k");
            s.set("k", "w");
            assert_eq!(LocalStore::open(&path).get("k"), Some("w"));
            let aside = dir
                .path()
                .join(format!("local-storage.json.damaged-{}", n + 1));
            assert_eq!(std::fs::read(aside).unwrap(), cut);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    /// GF780: a moment's read error isn't an empty file.
    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_read_now_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local-storage.json");
        let text = r#"{"claudius.theme":"paper","odd":{"n":[1]}}"#;
        std::fs::write(&path, text).unwrap();
        let mode = |m| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode(0o000);
        let mut s = LocalStore::open(&path);
        s.set("a", "1");
        assert!(flush(Duration::from_secs(5)));
        mode(0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        // The next change takes the earlier one along, and what isn't a text
        // stays.
        s.set("b", "2");
        assert!(flush(Duration::from_secs(5)));
        let now: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            now,
            serde_json::json!({
                "claudius.theme": "paper", "odd": {"n": [1]}, "a": "1", "b": "2"
            })
        );
    }

    /// GP29: a page change or a split nudge costs the main thread no file.
    #[test]
    fn changes_made_together_are_one_write_and_a_quit_right_after_keeps_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local-storage.json");
        let mut s = LocalStore::open(&path);
        let begun = std::time::Instant::now();
        for n in 0..20 {
            s.set_split_ratio(0.3 + f64::from(n) / 100.);
        }
        eprintln!("20 changes: {:?}", begun.elapsed());
        assert!(flush(Duration::from_secs(5)));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("0.49"), "{text}");
        // One, and one more each time this thread was held up for 50 ms among
        // them, or another test flushed the writer they share.
        assert!(s.file_writes() < 10, "{} writes", s.file_writes());
    }

    /// A write that failed is done with the next change.
    #[test]
    fn a_change_that_could_not_be_written_goes_with_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("sub");
        std::fs::write(&blocked, "a file, not a folder").unwrap();
        let path = blocked.join("local-storage.json");
        let mut s = LocalStore::open(&path);
        s.set("a", "1");
        assert!(flush(Duration::from_secs(5)));
        assert_eq!((s.get("a"), s.file_writes()), (Some("1"), 0));
        std::fs::remove_file(&blocked).unwrap();
        s.set("b", "2");
        let read = LocalStore::open(&path);
        assert_eq!((read.get("a"), read.get("b")), (Some("1"), Some("2")));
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
