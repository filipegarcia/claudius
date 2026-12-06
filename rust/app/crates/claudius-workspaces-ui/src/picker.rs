//! `DirectoryPicker` (components/workspaces/DirectoryPicker.tsx) as a
//! model: the listing of `GET /api/fs/dirs`, navigation, the macOS TCC
//! heads-up (`needsAck`, the acknowledged categories), and "New folder".
//! Reused by the Workspace settings page (U25). The view is
//! [`crate::view::picker::DirectoryPicker`].

use claudius_agent::js;

use crate::types::{
    Crumb, DirListing, DirsReply, NeedsAck, TCC_CATEGORIES, categorize_from_home, split_crumbs,
};

/// What the picker asks its host for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// `GET /api/fs/dirs?path=&ack=1`, then [`PickerModel::fetch_settled`]
    /// with the generation (a newer fetch aborts this one's answer).
    Fetch {
        generation: u64,
        path: Option<String>,
        ack: bool,
    },
    /// `POST /api/fs/dirs {parent, name}`, then
    /// [`PickerModel::create_settled`].
    CreateDir { parent: String, name: String },
    /// `persistAcked`: write the acknowledged categories
    /// ([`crate::types::acked_json`]).
    PersistAcked(Vec<String>),
}

/// The picker (see the module docs). Fields are the TS state's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerModel {
    pub data: Option<DirListing>,
    pub loading: bool,
    pub error: Option<String>,
    /// The directory to list (`undefined`: the server's root).
    pub target: Option<String>,
    /// The acknowledged TCC categories, in order.
    pub acked: Vec<String>,
    /// The heads-up's request, while it's open.
    pub pending_tcc: Option<NeedsAck>,
    pub creating: bool,
    pub new_name: String,
    pub create_error: Option<String>,
    pub create_busy: bool,
    generation: u64,
}

impl PickerModel {
    /// Opens at `initial_path` with the stored acknowledgments, and its
    /// first fetch.
    pub fn new(initial_path: Option<String>, acked: Vec<String>) -> (PickerModel, Vec<Out>) {
        let mut m = PickerModel {
            data: None,
            loading: true,
            error: None,
            target: initial_path,
            acked,
            pending_tcc: None,
            creating: false,
            new_name: String::new(),
            create_error: None,
            create_busy: false,
            generation: 0,
        };
        let out = m.fetch();
        (m, vec![out])
    }

    /// The fetch effect (DirectoryPicker.tsx:174): `path` when there's a
    /// target, `ack=1` when the target sits in an acknowledged category of
    /// the last listing's home.
    fn fetch(&mut self) -> Out {
        self.generation += 1;
        let ack = match (&self.target, self.data.as_ref().map(|d| d.home.as_str())) {
            (Some(t), Some(home)) => {
                categorize_from_home(t, home).is_some_and(|c| self.acked.iter().any(|a| a == c))
            }
            _ => false,
        };
        Out::Fetch {
            generation: self.generation,
            path: self.target.clone(),
            ack,
        }
    }

    /// `setTarget(next)`: the effect re-runs only when the target changes
    /// (React skips a same-value set).
    fn set_target(&mut self, next: Option<String>) -> Vec<Out> {
        if self.target == next {
            return Vec::new();
        }
        self.target = next;
        vec![self.fetch()]
    }

    /// `retryWithAck`: the target, and a forced re-run (`navTick`).
    fn retry_with_ack(&mut self, path: String) -> Vec<Out> {
        self.target = Some(path);
        vec![self.fetch()]
    }

    /// The fetch answered: `Ok` with what `res.json()` held, `Err` with the
    /// message (`e.error ?? HTTP <status>`, or the rejection's).
    pub fn fetch_settled(&mut self, generation: u64, reply: Result<DirsReply, String>) -> Vec<Out> {
        if generation != self.generation {
            return Vec::new();
        }
        let mut outs = Vec::new();
        match reply {
            Ok(DirsReply::NeedsAck(n)) => {
                if self.acked.contains(&n.category) {
                    // Acknowledged meanwhile: retry with the flag.
                    outs = self.retry_with_ack(n.path);
                } else {
                    self.pending_tcc = Some(n);
                }
            }
            Ok(DirsReply::Listing(l)) => {
                self.data = Some(l);
                self.error = None;
                self.pending_tcc = None;
            }
            Err(e) => self.error = Some(e),
        }
        // `.finally`: the request wasn't aborted.
        self.loading = false;
        outs
    }

    /// `load(next)` (DirectoryPicker.tsx:240): a protected category not
    /// acknowledged yet raises the heads-up instead; else the list loads.
    pub fn load(&mut self, next: Option<String>) -> Vec<Out> {
        if let (Some(n), Some(home)) = (&next, self.data.as_ref().map(|d| d.home.clone()))
            && let Some(cat) = categorize_from_home(n, &home)
            && !self.acked.iter().any(|a| a == cat)
        {
            self.pending_tcc = Some(NeedsAck {
                category: cat.into(),
                path: n.clone(),
            });
            return Vec::new();
        }
        self.loading = true;
        self.set_target(next)
    }

    /// Home.
    pub fn home(&mut self) -> Vec<Out> {
        match self.data.as_ref().map(|d| d.home.clone()) {
            Some(h) => self.load(Some(h)),
            None => Vec::new(),
        }
    }

    /// Up (disabled without a parent).
    pub fn up(&mut self) -> Vec<Out> {
        match self.data.as_ref().and_then(|d| d.parent.clone()) {
            Some(p) => self.load(Some(p)),
            None => Vec::new(),
        }
    }

    pub fn can_go_up(&self) -> bool {
        self.data.as_ref().is_some_and(|d| d.parent.is_some())
    }

    /// Refresh: `load(data.path)`.
    pub fn refresh(&mut self) -> Vec<Out> {
        match self.data.as_ref().map(|d| d.path.clone()) {
            Some(p) => self.load(Some(p)),
            None => Vec::new(),
        }
    }

    /// The heads-up's Continue (DirectoryPicker.tsx:504): acknowledge the
    /// category, persist it, retry with `ack=1`.
    pub fn ack_continue(&mut self) -> Vec<Out> {
        let Some(p) = self.pending_tcc.take() else {
            return Vec::new();
        };
        if !self.acked.contains(&p.category) {
            self.acked.push(p.category.clone());
        }
        let mut outs = vec![Out::PersistAcked(self.acked.clone())];
        self.loading = true;
        outs.extend(self.retry_with_ack(p.path));
        outs
    }

    /// The heads-up's Cancel: the previous listing stays.
    pub fn ack_cancel(&mut self) {
        self.pending_tcc = None;
    }

    /// The breadcrumbs of the listed path.
    pub fn crumbs(&self) -> Vec<Crumb> {
        self.data
            .as_ref()
            .map(|d| split_crumbs(&d.path))
            .unwrap_or_default()
    }

    /// "No subdirectories." (DirectoryPicker.tsx:401).
    pub fn shows_empty(&self) -> bool {
        self.data.as_ref().is_some_and(|d| d.entries.is_empty()) && !self.loading && !self.creating
    }

    /// The subtitle: the listed path, `…` before the first listing.
    pub fn subtitle(&self) -> String {
        self.data
            .as_ref()
            .map(|d| d.path.clone())
            .unwrap_or_else(|| "\u{2026}".into())
    }

    /// "Pick this folder": the listed path.
    pub fn pick(&self) -> Option<String> {
        self.data.as_ref().map(|d| d.path.clone())
    }

    // ---- New folder ----------------------------------------------------------

    /// The New-folder button (disabled without a listing or while open).
    pub fn new_folder_disabled(&self) -> bool {
        self.data.is_none() || self.creating
    }

    pub fn open_create(&mut self) {
        self.new_name.clear();
        self.create_error = None;
        self.creating = true;
    }

    /// Cancel / Escape (not while the create runs).
    pub fn cancel_create(&mut self) {
        if self.create_busy {
            return;
        }
        self.creating = false;
        self.new_name.clear();
        self.create_error = None;
    }

    /// Typing clears the error.
    pub fn set_new_name(&mut self, text: &str) {
        self.new_name = text.to_owned();
        self.create_error = None;
    }

    /// Create's `disabled`.
    pub fn create_disabled(&self) -> bool {
        self.create_busy || js::trim(&self.new_name).is_empty()
    }

    pub fn create_label(&self) -> &'static str {
        if self.create_busy {
            "Creating\u{2026}"
        } else {
            "Create"
        }
    }

    /// Enter / Create (DirectoryPicker.tsx:297): the client-side checks,
    /// then the POST.
    pub fn submit_create(&mut self) -> Vec<Out> {
        if self.create_busy {
            return Vec::new();
        }
        let name = js::trim(&self.new_name).to_owned();
        if name.is_empty() {
            self.create_error = Some("Name is required".into());
            return Vec::new();
        }
        if name.contains(['/', '\\', '\0']) || name == "." || name == ".." {
            self.create_error = Some("Invalid folder name".into());
            return Vec::new();
        }
        let Some(parent) = self.data.as_ref().map(|d| d.path.clone()) else {
            return Vec::new();
        };
        self.create_busy = true;
        self.create_error = None;
        vec![Out::CreateDir { parent, name }]
    }

    /// The POST answered: into the new folder, or the error under the row.
    pub fn create_settled(&mut self, reply: Result<String, String>) -> Vec<Out> {
        self.create_busy = false;
        match reply {
            Ok(path) => {
                self.creating = false;
                self.load(Some(path))
            }
            Err(e) => {
                self.create_error = Some(e);
                Vec::new()
            }
        }
    }
}

/// Whether `category` is one of the six (an unknown one from storage is
/// kept but never matches a path).
pub fn is_category(category: &str) -> bool {
    TCC_CATEGORIES.contains(&category)
}
