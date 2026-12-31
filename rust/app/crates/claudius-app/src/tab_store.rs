//! The window's `sessionStorage` (U04f): what a browser tab keeps across
//! its page's navigations and reloads, and drops with the tab.
//!
//! The React app mounts `ChatSurface` (and `useSession` in it) once per
//! chat page, so a trip to the Git page and back is a new mount; a
//! workspace switch is even a new document (`useWorkspaces`' `select` sets
//! `window.location.href`). Its `sessionStorage` outlives all of that. The
//! shell keeps one [`TabStore`] per window ([`WindowTab`]) and hands it to
//! each chat it mounts ([`crate::chat::AppEnv`]): every mount reads what
//! the last one wrote, and a second window starts empty.
//!
//! The keys the React app keeps there, and where the native app keeps them:
//!
//! | Key | Written by | Here |
//! |---|---|---|
//! | `claudius:boot-pending` | the boot guard (`markBootAttempt`, `clearBootAttemptFor`) | this store |
//! | `claudius:boot-force` | "Open anyway" (`openSkippedBootSession`) | this store |
//! | `cleared:<session>` | ChatSurface's `/clear` and its Clear button | this store, through each composer the shell makes (U07k) |
//! | `claudius.autofix-draft` | Customize's "Auto-fix conflicts", read by `?prefill=1` | none: no Customize (U17) |
//! | `claudius.queue.<session>` | the pre-server-queue client, drained on mount | none: a native client never wrote it |
//!
//! **Page loads.** The boot guard tells this page load's marker from an
//! earlier one's by `performance.timeOrigin`, which a client-side
//! navigation keeps and a document load renews. [`WindowTab::page`] gives
//! that id ([`TabPage::load`]): the same for every chat mounted on the
//! same page, new after the chat asks for a page load
//! ([`WindowTab::reload`], `location.assign`) and when the window comes to
//! another workspace ([`WindowTab::visit`]).

use std::sync::{Arc, Mutex, MutexGuard};

use claudius_client::boot_guard::TabStorage;
use claudius_client::{ClientEnv as _, JsThrow, MemStorage, SystemEnv};
use claudius_transport::Lanes;

/// A window's `sessionStorage`. Clones share it (the chats' tasks on the
/// engine's runtime, the shell on the UI thread); like the browser's, it
/// never throws and keeps keys in insertion order.
#[derive(Clone, Debug, Default)]
pub struct TabStore(Arc<Mutex<MemStorage>>);

impl TabStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn items(&self) -> MutexGuard<'_, MemStorage> {
        // A chat task that panicked mid-call left the map whole: each call
        // is one insert or remove.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `getItem`.
    pub fn get(&self, key: &str) -> Option<String> {
        self.items().0.get(key).cloned()
    }

    /// `setItem`.
    pub fn set(&self, key: &str, value: &str) {
        self.items().0.insert(key.to_owned(), value.to_owned());
    }

    /// `removeItem`.
    pub fn remove(&self, key: &str) {
        self.items().0.shift_remove(key);
    }

    /// The keys, in the order they were first set.
    pub fn keys(&self) -> Vec<String> {
        self.items().0.keys().cloned().collect()
    }

    /// The same window's storage (a clone of it), not just equal contents.
    pub fn ptr_eq(&self, other: &TabStore) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl TabStorage for TabStore {
    fn get_item(&mut self, key: &str) -> Result<Option<String>, JsThrow> {
        Ok(self.get(key))
    }

    fn set_item(&mut self, key: &str, value: &str) -> Result<(), JsThrow> {
        self.set(key, value);
        Ok(())
    }

    fn remove_item(&mut self, key: &str) -> Result<(), JsThrow> {
        self.remove(key);
        Ok(())
    }
}

/// The composer's `cleared:<id>` keys (U07k), in the window's storage.
impl claudius_composer::SessionStorage for TabStore {
    fn get_item(&self, key: &str) -> Option<String> {
        self.get(key)
    }

    fn set_item(&self, key: &str, value: &str) {
        self.set(key, value);
    }

    fn remove_item(&self, key: &str) {
        self.remove(key);
    }
}

/// The page a chat mounts on: its window's storage, and the page load
/// (`performance.timeOrigin`, the boot guard's `load`).
#[derive(Clone, Debug)]
pub struct TabPage {
    pub storage: TabStore,
    pub load: f64,
    /// The window's sessions' write lanes (GF183): a page's last writes go
    /// out before the next page's.
    pub lanes: Lanes,
}

impl TabPage {
    /// A page in a window of its own: an empty storage, loaded now.
    pub fn new() -> Self {
        TabPage {
            storage: TabStore::new(),
            load: SystemEnv.now_ms(),
            lanes: Lanes::new(),
        }
    }
}

impl Default for TabPage {
    fn default() -> Self {
        Self::new()
    }
}

/// A window's storage and its page loads (see the module docs). The shell
/// owns one; it outlives the chats the window mounts and dies with it.
#[derive(Debug, Default)]
pub struct WindowTab {
    storage: TabStore,
    lanes: Lanes,
    /// The workspace the window's page is on.
    workspace: Option<String>,
    /// The current page load's id, once a chat mounted on it.
    load: Option<f64>,
    /// A page load happened since: the next chat mounts on a new page.
    due: bool,
}

impl WindowTab {
    pub fn new() -> Self {
        Self::default()
    }

    /// The write lanes, which the split pane's and the pop-outs' chats share:
    /// a session's draft goes from one box to another (GF520).
    pub(crate) fn lanes(&self) -> Lanes {
        self.lanes.clone()
    }

    /// The window's `sessionStorage`.
    pub fn storage(&self) -> &TabStore {
        &self.storage
    }

    /// The window is on a page of `workspace` (`None`: a page outside
    /// any, which keeps the page). Coming to another workspace is a page
    /// load, as the React `select` is.
    pub fn visit(&mut self, workspace: Option<&str>) {
        if let Some(ws) = workspace
            && self.workspace.as_deref() != Some(ws)
        {
            self.workspace = Some(ws.to_owned());
            self.due = true;
        }
    }

    /// The chat asked for a page load (`location.assign`): the next chat
    /// mounts on a new page.
    pub fn reload(&mut self) {
        self.due = true;
    }

    /// The page a chat mounts on: the current one, or one loaded `now`
    /// when a page load happened since the last mount (or none mounted
    /// yet). A page load's id is later than the last one's, even within
    /// the same millisecond.
    pub fn page(&mut self, now: f64) -> TabPage {
        let load = match self.load {
            Some(load) if !self.due => load,
            last => {
                let load = last.map_or(now, |l| now.max(l + 1.0));
                self.load = Some(load);
                self.due = false;
                load
            }
        };
        TabPage {
            storage: self.storage.clone(),
            load,
            lanes: self.lanes.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use claudius_client::boot_guard::TabStorage as _;

    use super::{TabPage, TabStore, WindowTab};

    #[test]
    fn clones_share_one_storage() {
        let a = TabStore::new();
        let mut b = a.clone();
        assert!(a.ptr_eq(&b));
        assert!(!a.ptr_eq(&TabStore::new()));
        b.set_item("k", "v").unwrap();
        b.set_item("j", "w").unwrap();
        assert_eq!(a.get("k").as_deref(), Some("v"));
        assert_eq!(b.get_item("j").unwrap().as_deref(), Some("w"));
        // Insertion order, a re-set key keeps its place.
        a.set("k", "v2");
        assert_eq!(a.keys(), ["k", "j"]);
        assert_eq!(b.get_item("k").unwrap().as_deref(), Some("v2"));
        b.remove_item("k").unwrap();
        assert_eq!(a.get("k"), None);
        assert_eq!(a.keys(), ["j"]);
        // Removing what isn't there is fine.
        a.remove("nope");
        assert_eq!(b.get_item("nope").unwrap(), None);
    }

    #[test]
    fn a_page_of_its_own_has_its_own_storage() {
        let (a, b) = (TabPage::new(), TabPage::default());
        assert!(!a.storage.ptr_eq(&b.storage));
        assert!(a.load > 0.0);
        assert!(a.storage.keys().is_empty());
    }

    #[test]
    fn chats_on_one_page_share_its_load() {
        let mut tab = WindowTab::new();
        tab.visit(Some("wks_a"));
        let first = tab.page(1000.0);
        assert_eq!(first.load, 1000.0);
        assert!(first.storage.ptr_eq(tab.storage()));
        // Away and back in the same workspace, a page outside any: the
        // same page.
        tab.visit(Some("wks_a"));
        tab.visit(None);
        tab.visit(Some("wks_a"));
        let again = tab.page(5000.0);
        assert_eq!(again.load, 1000.0);
        assert!(again.storage.ptr_eq(&first.storage));
    }

    #[test]
    fn a_page_load_starts_a_new_page_with_the_same_storage() {
        let mut tab = WindowTab::new();
        tab.visit(Some("wks_a"));
        let a = tab.page(1000.0);
        // Another workspace: `select` loads the document.
        tab.visit(Some("wks_b"));
        let b = tab.page(2000.0);
        assert_eq!(b.load, 2000.0);
        assert_eq!(tab.page(3000.0).load, 2000.0, "once per page load");
        // And back again.
        tab.visit(Some("wks_a"));
        assert_eq!(tab.page(4000.0).load, 4000.0);
        // The chat's `location.assign`.
        tab.reload();
        assert_eq!(tab.page(4500.0).load, 4500.0);
        assert_eq!(tab.page(4600.0).load, 4500.0);
        // Two page loads within a millisecond still differ, and a clock
        // that went back never repeats an earlier load.
        tab.reload();
        assert_eq!(tab.page(4500.0).load, 4501.0);
        tab.reload();
        assert_eq!(tab.page(10.0).load, 4502.0);
        assert!(a.storage.ptr_eq(&b.storage));
        assert!(b.storage.ptr_eq(tab.storage()));
    }

    #[test]
    fn a_new_window_starts_empty() {
        let mut one = WindowTab::new();
        one.visit(Some("wks_a"));
        one.page(1000.0).storage.set("claudius:boot-force", "s1");
        let mut two = WindowTab::new();
        two.visit(Some("wks_a"));
        let page = two.page(1000.0);
        assert!(!page.storage.ptr_eq(one.storage()));
        assert_eq!(page.storage.get("claudius:boot-force"), None);
        assert_eq!(one.storage().keys(), ["claudius:boot-force"]);
    }
}
