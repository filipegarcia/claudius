//! ChatSurface's `cleared:<id>` keys (U07k): the session `/clear` (or the
//! header's Clear) left behind, kept in the window's `sessionStorage`
//! under the key of the session it made (ChatSurface.tsx:1226, :2499),
//! read when a session binds (:337), removed by `/rewind`, the banner's
//! Rewind and its × (:1898, :2678, :2686).
//!
//! The composer reads and writes them through a [`SessionStorage`]: the
//! window's (the shell hands its `TabStore` to every composer it makes,
//! so a remade composer still knows), else its own
//! ([`MemSessionStorage`], one per composer).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

/// A window's `sessionStorage`, as the composer uses it: it never throws.
pub trait SessionStorage: Send + Sync {
    /// `getItem`.
    fn get_item(&self, key: &str) -> Option<String>;
    /// `setItem`.
    fn set_item(&self, key: &str, value: &str);
    /// `removeItem`.
    fn remove_item(&self, key: &str);
}

/// A storage of the composer's own, for a host that hands none.
#[derive(Debug, Default)]
pub struct MemSessionStorage(Mutex<HashMap<String, String>>);

impl MemSessionStorage {
    fn items(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The keys and values it holds, sorted by key.
    pub fn items_sorted(&self) -> Vec<(String, String)> {
        let mut items: Vec<_> = self.items().clone().into_iter().collect();
        items.sort();
        items
    }
}

impl SessionStorage for MemSessionStorage {
    fn get_item(&self, key: &str) -> Option<String> {
        self.items().get(key).cloned()
    }

    fn set_item(&self, key: &str, value: &str) {
        self.items().insert(key.to_owned(), value.to_owned());
    }

    fn remove_item(&self, key: &str) {
        self.items().remove(key);
    }
}

/// The key ChatSurface keeps `session_id`'s cleared-from under.
pub fn cleared_key(session_id: &str) -> String {
    format!("cleared:{session_id}")
}

/// The composer's view of the `cleared:<id>` keys.
#[derive(Clone)]
pub(crate) struct ClearedFrom(Arc<dyn SessionStorage>);

impl Default for ClearedFrom {
    fn default() -> Self {
        Self(Arc::new(MemSessionStorage::default()))
    }
}

impl fmt::Debug for ClearedFrom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClearedFrom(..)")
    }
}

impl ClearedFrom {
    pub(crate) fn with(storage: Arc<dyn SessionStorage>) -> Self {
        Self(storage)
    }

    pub(crate) fn get(&self, session_id: &str) -> Option<String> {
        self.0.get_item(&cleared_key(session_id))
    }

    pub(crate) fn insert(&self, session_id: &str, from: &str) {
        self.0.set_item(&cleared_key(session_id), from);
    }

    pub(crate) fn remove(&self, session_id: &str) {
        self.0.remove_item(&cleared_key(session_id));
    }
}
