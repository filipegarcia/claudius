//! [`FixtureWorkspacesData`]: the dialogs' data from memory, for the
//! screenshots and the view tests. Its folders are a made-up tree under a
//! made-up home (`/Users/demo`): it never reads or writes the disk. It
//! answers as the routes do (the `needsAck` sentinel for a protected
//! folder without `ack=1`, `folder already exists`, `rootPath does not
//! exist`) and logs every request.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use futures::future::{BoxFuture, FutureExt as _, ready};
use serde_json::{Map, Value, json};

use crate::data::WorkspacesData;
use crate::form::{Reply, SubmitInput};
use crate::move_sessions::PreviewCounts;
use crate::types::{DirEntry, DirListing, DirsReply, ModelOption, NeedsAck, categorize_from_home};

/// One logged request: `"<METHOD> <url>"` and its body.
#[derive(Clone, Debug, PartialEq)]
pub struct Logged {
    pub request: String,
    pub body: Value,
}

#[derive(Debug, Default)]
struct State {
    home: String,
    /// Every folder, by absolute path.
    dirs: BTreeMap<String, ()>,
    workspaces: Vec<Value>,
    next_id: u32,
    agents: Vec<String>,
    models: Vec<ModelOption>,
    accounts: bool,
    log: Vec<Logged>,
    fail_create: Option<String>,
    fail_upload: bool,
    fail_list: Option<String>,
    preview: Option<PreviewCounts>,
}

/// See the module docs.
#[derive(Clone, Default)]
pub struct FixtureWorkspacesData {
    state: Arc<Mutex<State>>,
}

impl FixtureWorkspacesData {
    /// An empty home.
    pub fn new(home: &str) -> Self {
        let f = FixtureWorkspacesData::default();
        {
            let mut s = f.state.lock().unwrap();
            s.home = home.to_owned();
            s.dirs.insert(home.to_owned(), ());
            s.next_id = 1;
        }
        f
    }

    /// The demo: `/Users/demo` with a few projects, the macOS folders and
    /// two agents.
    pub fn demo() -> Self {
        let f = FixtureWorkspacesData::new("/Users/demo");
        for d in [
            "Desktop",
            "Documents",
            "Downloads",
            "Pictures",
            "projects",
            "projects/claudius",
            "projects/claudius/app",
            "projects/claudius/rust",
            "projects/website",
            "projects/notes",
            "Documents/thesis",
        ] {
            f.add_dir(&format!("/Users/demo/{d}"));
        }
        {
            let mut s = f.state.lock().unwrap();
            s.agents = vec!["reviewer".into(), "docs-writer".into()];
            s.models = vec![
                ModelOption {
                    value: "default".into(),
                    display_name: "Default (recommended)".into(),
                    description: "Whichever model the SDK currently advertises as default.".into(),
                },
                ModelOption {
                    value: "opus".into(),
                    display_name: "Opus".into(),
                    description: "Most capable for complex work".into(),
                },
                ModelOption {
                    value: "haiku".into(),
                    display_name: "Haiku".into(),
                    description: "Fastest for quick answers".into(),
                },
            ];
            s.accounts = true;
        }
        f
    }

    /// Adds a folder (and its parents up to the home).
    pub fn add_dir(&self, path: &str) {
        let mut s = self.state.lock().unwrap();
        let mut cur = path.to_owned();
        loop {
            s.dirs.insert(cur.clone(), ());
            match cur.rfind('/') {
                Some(0) | None => break,
                Some(i) => cur.truncate(i),
            }
            if cur.len() < s.home.len() {
                break;
            }
        }
    }

    pub fn set_accounts(&self, on: bool) {
        self.state.lock().unwrap().accounts = on;
    }

    /// The next create fails with this error.
    pub fn fail_create(&self, error: Option<&str>) {
        self.state.lock().unwrap().fail_create = error.map(str::to_owned);
    }

    pub fn fail_upload(&self, on: bool) {
        self.state.lock().unwrap().fail_upload = on;
    }

    /// Every listing fails with this message.
    pub fn fail_list(&self, error: Option<&str>) {
        self.state.lock().unwrap().fail_list = error.map(str::to_owned);
    }

    pub fn set_preview(&self, p: Option<PreviewCounts>) {
        self.state.lock().unwrap().preview = p;
    }

    pub fn add_workspace(&self, ws: Value) {
        self.state.lock().unwrap().workspaces.push(ws);
    }

    pub fn workspaces(&self) -> Vec<Value> {
        self.state.lock().unwrap().workspaces.clone()
    }

    /// The requests so far.
    pub fn log(&self) -> Vec<Logged> {
        self.state.lock().unwrap().log.clone()
    }

    fn record(&self, request: String, body: Value) {
        self.state
            .lock()
            .unwrap()
            .log
            .push(Logged { request, body });
    }

    fn listing(s: &State, path: &str) -> DirListing {
        let prefix = if path == "/" {
            "/".to_owned()
        } else {
            format!("{path}/")
        };
        let mut entries: Vec<DirEntry> = s
            .dirs
            .keys()
            .filter_map(|d| {
                let rest = d.strip_prefix(&prefix)?;
                (!rest.is_empty() && !rest.contains('/') && !rest.starts_with('.')).then(|| {
                    DirEntry {
                        name: rest.to_owned(),
                        path: d.clone(),
                        protected: categorize_from_home(d, &s.home).is_some()
                            && d.matches('/').count() == s.home.matches('/').count() + 1,
                    }
                })
            })
            .collect();
        entries.sort_by(|a, b| claudius_core::collate::locale_compare(&a.name, &b.name));
        let parent = match path.rfind('/') {
            _ if path == s.home => None,
            Some(0) => Some("/".to_owned()),
            Some(i) => Some(path[..i].to_owned()),
            None => None,
        };
        DirListing {
            path: path.to_owned(),
            parent,
            entries,
            home: s.home.clone(),
        }
    }
}

impl WorkspacesData for FixtureWorkspacesData {
    fn create(&self, input: &SubmitInput) -> BoxFuture<'static, Reply<Value>> {
        self.record("POST /api/workspaces".into(), input.to_json());
        let mut s = self.state.lock().unwrap();
        if let Some(e) = s.fail_create.take() {
            return ready(Reply::Failed(e)).boxed();
        }
        if !s.dirs.contains_key(&input.root_path) {
            return ready(Reply::Failed("rootPath does not exist".into())).boxed();
        }
        let id = format!("wks_{:012x}", 0xf1c7_0000u64 + u64::from(s.next_id));
        s.next_id += 1;
        let icon = input
            .icon
            .as_ref()
            .map(|i| i.to_json())
            .unwrap_or_else(|| json!({"kind": "letter", "letter": "C", "color": "#d97757"}));
        let ws = json!({
            "id": id,
            "name": input.name,
            "rootPath": input.root_path,
            "icon": icon,
            "createdAt": 0,
            "updatedAt": 0,
            "defaults": Value::Object(input.defaults.clone()),
        });
        s.workspaces.push(ws.clone());
        ready(Reply::Ok(ws)).boxed()
    }

    fn update(&self, id: &str, patch: Value) -> BoxFuture<'static, bool> {
        self.record(format!("PATCH /api/workspaces/{id}"), patch.clone());
        let mut s = self.state.lock().unwrap();
        let Some(ws) = s
            .workspaces
            .iter_mut()
            .find(|w| w.get("id").and_then(Value::as_str) == Some(id))
        else {
            return ready(false).boxed();
        };
        if let (Some(w), Some(p)) = (ws.as_object_mut(), patch.as_object()) {
            for (k, v) in p {
                w.insert(k.clone(), v.clone());
            }
        }
        ready(true).boxed()
    }

    fn remove(&self, id: &str) -> BoxFuture<'static, bool> {
        self.record(format!("DELETE /api/workspaces/{id}"), Value::Null);
        let mut s = self.state.lock().unwrap();
        let before = s.workspaces.len();
        s.workspaces
            .retain(|w| w.get("id").and_then(Value::as_str) != Some(id));
        ready(s.workspaces.len() != before).boxed()
    }

    fn reorder(&self, ids: &[String]) -> BoxFuture<'static, bool> {
        self.record("POST /api/workspaces/reorder".into(), json!({ "ids": ids }));
        let mut s = self.state.lock().unwrap();
        let mut next = Vec::new();
        for id in ids {
            if let Some(w) = s
                .workspaces
                .iter()
                .find(|w| w.get("id").and_then(Value::as_str) == Some(id))
            {
                next.push(w.clone());
            }
        }
        s.workspaces = next;
        ready(true).boxed()
    }

    fn upload_icon(&self, id: &str, bytes: Vec<u8>) -> BoxFuture<'static, bool> {
        self.record(
            format!("POST /api/workspaces/{id}/icon"),
            json!({ "bytes": bytes.len() }),
        );
        if self.state.lock().unwrap().fail_upload {
            return ready(false).boxed();
        }
        self.update(id, json!({"icon": {"kind": "image", "ext": "png"}}))
    }

    fn list_dirs(
        &self,
        path: Option<&str>,
        ack: bool,
    ) -> BoxFuture<'static, Result<DirsReply, String>> {
        let mut q = Vec::new();
        if let Some(p) = path {
            q.push(("path", p));
        }
        if ack {
            q.push(("ack", "1"));
        }
        self.record(
            format!("GET /api/fs/dirs?{}", crate::data::search_params(&q)),
            Value::Null,
        );
        let s = self.state.lock().unwrap();
        if let Some(e) = &s.fail_list {
            return ready(Err(e.clone())).boxed();
        }
        let path = path.unwrap_or(&s.home).to_owned();
        if path != s.home && !path.starts_with(&format!("{}/", s.home)) {
            return ready(Err("path outside allowed root".into())).boxed();
        }
        if let Some(cat) = categorize_from_home(&path, &s.home)
            && !ack
        {
            return ready(Ok(DirsReply::NeedsAck(NeedsAck {
                category: cat.into(),
                path,
            })))
            .boxed();
        }
        if !s.dirs.contains_key(&path) {
            return ready(Err("path does not exist".into())).boxed();
        }
        ready(Ok(DirsReply::Listing(Self::listing(&s, &path)))).boxed()
    }

    fn create_dir(&self, parent: &str, name: &str) -> BoxFuture<'static, Result<String, String>> {
        self.record(
            "POST /api/fs/dirs".into(),
            json!({ "parent": parent, "name": name }),
        );
        let target = format!("{}/{name}", parent.trim_end_matches('/'));
        let mut s = self.state.lock().unwrap();
        if s.dirs.contains_key(&target) {
            return ready(Err("folder already exists".into())).boxed();
        }
        s.dirs.insert(target.clone(), ());
        ready(Ok(target)).boxed()
    }

    fn agent_names(&self, cwd: &str) -> BoxFuture<'static, Option<Vec<String>>> {
        self.record(
            format!(
                "GET /api/agents?cwd={}",
                crate::data::encode_uri_component(cwd)
            ),
            Value::Null,
        );
        ready(Some(self.state.lock().unwrap().agents.clone())).boxed()
    }

    fn models(&self) -> BoxFuture<'static, Result<Vec<ModelOption>, String>> {
        self.record("GET /api/models".into(), Value::Null);
        ready(Ok(self.state.lock().unwrap().models.clone())).boxed()
    }

    fn has_accounts(&self) -> BoxFuture<'static, bool> {
        self.record("GET /api/accounts".into(), Value::Null);
        ready(self.state.lock().unwrap().accounts).boxed()
    }

    fn move_preview(&self, id: &str) -> BoxFuture<'static, Option<PreviewCounts>> {
        self.record(
            format!("GET /api/workspaces/{id}/move-sessions"),
            Value::Null,
        );
        ready(self.state.lock().unwrap().preview.clone()).boxed()
    }
}

/// A store entry for the fixtures: a letter icon.
pub fn sample_workspace(id: &str, name: &str, root: &str, color: &str) -> Value {
    let letter = crate::types::derived_letter(name, "?");
    let mut m = Map::new();
    m.insert("id".into(), id.into());
    m.insert("name".into(), name.into());
    m.insert("rootPath".into(), root.into());
    m.insert(
        "icon".into(),
        json!({"kind": "letter", "letter": letter, "color": color}),
    );
    m.insert("createdAt".into(), 0.into());
    m.insert("updatedAt".into(), 0.into());
    Value::Object(m)
}
