//! [`FixtureWorkspacesData`]: the dialogs' data from memory, for the
//! screenshots and the view tests. Its folders are a made-up tree under a
//! made-up home (`/Users/demo`): it never reads or writes the disk. It
//! answers as the routes do (the `needsAck` sentinel for a protected
//! folder without `ack=1`, `folder already exists`, `rootPath does not
//! exist`) and logs every request. Its sign-in never leaves it: the start
//! hands out the Account page's placeholder flow
//! (`claudius_usage::fixture::DEMO_AUTH_URL`), and the complete answers as
//! the route's checks do (an empty flow id or code is refused before any
//! exchange; an empty label signs in, U24a2).
//!
//! Its workspaces live in a [`WorkspaceStore`]: its own [`MemoryStore`], or
//! one shared with the shell's fixture (U25b), so the dialogs, the Workspace
//! page and the rail read and write one list. A store that also holds the
//! sessions answers the move-sessions preview and the move from them, as the
//! route does ([`FixtureWorkspacesData::relocate`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use claudius_agent::js;
use futures::future::{BoxFuture, FutureExt as _, ready};
use serde_json::{Map, Value, json};

use crate::data::WorkspacesData;
use crate::form::{Reply, SubmitInput};
use crate::move_sessions::PreviewCounts;
use crate::types::{
    DirEntry, DirListing, DirsReply, ModelOption, NeedsAck, ProbeOption, categorize_from_home,
};
use crate::welcome::{OAuthError, OAuthFlow};

/// The fixture's sign-in flow id.
pub const DEMO_FLOW_ID: &str = "oauth_0123456789abcdef";

/// The route's refusal of a complete without a truthy `flowId` and `code`
/// and a string `label` (route.ts:47-54). An empty label is a string: it
/// signs in (U24a2).
pub const FIELDS_REQUIRED: &str = "flowId, code, label required";

/// A sign-in answer the fixture holds back until
/// [`FixtureWorkspacesData::release_oauth`]: where it goes, and what.
type Held<T> = Option<(futures::channel::oneshot::Sender<T>, T)>;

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
    next_id: u32,
    agents: Vec<String>,
    models: Vec<ModelOption>,
    fail_models: Option<String>,
    probe_models: Vec<ProbeOption>,
    fail_probe_models: Option<String>,
    accounts: bool,
    log: Vec<Logged>,
    fail_create: Option<String>,
    fail_upload: bool,
    fail_list: Option<String>,
    preview: Option<PreviewCounts>,
    /// The start's answer (`None`: the demo flow).
    oauth_start: Option<Result<OAuthFlow, String>>,
    /// The complete's answer (`None`: as the route's checks).
    oauth_complete: Option<Result<(), OAuthError>>,
    /// Hold the sign-in answers until released (the busy states).
    hold_oauth: bool,
    held_start: Held<Result<OAuthFlow, String>>,
    held_complete: Held<Result<(), OAuthError>>,
}

/// Where [`FixtureWorkspacesData`] keeps its workspaces (`GET
/// /api/workspaces`' list, each entry as the store file holds it).
pub trait WorkspaceStore: Send + Sync + 'static {
    /// The entries, in order.
    fn workspaces(&self) -> Vec<Value>;
    /// Changes the entries in place (a create, an edit, a delete, a
    /// reorder).
    fn edit(&self, f: &mut dyn FnMut(&mut Vec<Value>));
    /// The sessions under `root`: how many, and how many of them are not
    /// idle (the move preview's `count` and `busy`, route.ts:24-30).
    /// `None`: the store holds no sessions.
    fn sessions_under(&self, _root: &str) -> Option<(u64, u64)> {
        None
    }
    /// The move's relocation: the sessions under `from` now live under `to`;
    /// how many moved. `None`: the store holds no sessions.
    fn move_sessions(&self, _from: &str, _to: &str) -> Option<u64> {
        None
    }
    /// An uploaded icon's bytes (`POST /api/workspaces/<id>/icon`), for
    /// whoever draws the workspace.
    fn set_icon(&self, _id: &str, _bytes: &[u8]) {}
}

/// A [`WorkspaceStore`] of its own: a list in memory, no sessions.
#[derive(Debug, Default)]
pub struct MemoryStore(Mutex<Vec<Value>>);

impl WorkspaceStore for MemoryStore {
    fn workspaces(&self) -> Vec<Value> {
        self.0.lock().unwrap().clone()
    }

    fn edit(&self, f: &mut dyn FnMut(&mut Vec<Value>)) {
        f(&mut self.0.lock().unwrap());
    }
}

/// `w.id === id`.
fn has_id(w: &Value, id: &str) -> bool {
    w.get("id").and_then(Value::as_str) == Some(id)
}

/// The move route's refusal of busy sessions (route.ts:79-89).
pub fn busy_error(n: u64) -> String {
    let (verb, them) = if n == 1 {
        (" is", "it")
    } else {
        ("s are", "them")
    };
    format!(
        "{n} chat{verb} still working in this workspace. Wait for {them} to finish (or stop \
         {them}), then save again."
    )
}

/// See the module docs.
#[derive(Clone)]
pub struct FixtureWorkspacesData {
    state: Arc<Mutex<State>>,
    store: Arc<dyn WorkspaceStore>,
}

impl Default for FixtureWorkspacesData {
    fn default() -> Self {
        FixtureWorkspacesData {
            state: Arc::default(),
            store: Arc::new(MemoryStore::default()),
        }
    }
}

impl FixtureWorkspacesData {
    /// The same folders and answers over `store`'s workspaces instead of
    /// its own (the shell's fixture's, U25b). Call it before cloning: the
    /// clones share the store they were made with.
    pub fn with_store(mut self, store: Arc<dyn WorkspaceStore>) -> Self {
        self.store = store;
        self
    }

    /// The move's server side (`POST /api/workspaces/<id>/move-sessions`,
    /// route.ts:44-100) over a store that holds sessions: the new root must
    /// be a folder (`400 rootPath does not exist`), the same root moves
    /// nothing, a session that isn't idle refuses the move (`409`), else
    /// the sessions under the root move to `to` and the root follows. How
    /// many moved, or the refusal's status and `error`. `None`: the store
    /// holds no sessions, or there's no such workspace.
    pub fn relocate(&self, id: &str, to: &str) -> Option<Result<u64, (u16, String)>> {
        let list = self.store.workspaces();
        let from = list
            .iter()
            .find(|w| has_id(w, id))?
            .get("rootPath")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let (_, busy) = self.store.sessions_under(&from)?;
        if !self.state.lock().unwrap().dirs.contains_key(to) {
            return Some(Err((400, "rootPath does not exist".into())));
        }
        if to == from {
            return Some(Ok(0));
        }
        if busy > 0 {
            return Some(Err((409, busy_error(busy))));
        }
        let moved = self.store.move_sessions(&from, to).unwrap_or(0);
        self.store.edit(&mut |l| {
            if let Some(w) = l.iter_mut().find(|w| has_id(w, id)) {
                w["rootPath"] = to.into();
            }
        });
        Some(Ok(moved))
    }

    /// The preview from a store that holds sessions (route.ts:19-34).
    fn store_preview(&self, id: &str) -> Option<PreviewCounts> {
        let list = self.store.workspaces();
        let root = list
            .iter()
            .find(|w| has_id(w, id))?
            .get("rootPath")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (count, busy) = self.store.sessions_under(root)?;
        let shared_with = list
            .iter()
            .filter(|w| !has_id(w, id) && w.get("rootPath").and_then(Value::as_str) == Some(root))
            .map(|w| js::to_string(w.get("name")))
            .collect();
        Some(PreviewCounts {
            count: Some(count),
            busy,
            shared_with,
        })
    }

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
                    resolved_model: Some("claude-sonnet-4-6".into()),
                    display_name: "Default (recommended)".into(),
                    description: "Whichever model the SDK currently advertises as default.".into(),
                    supports_effort: true,
                    supports_fast_mode: false,
                },
                ModelOption {
                    value: "opus".into(),
                    resolved_model: Some("claude-opus-4-6".into()),
                    display_name: "Opus".into(),
                    description: "Most capable for complex work".into(),
                    supports_effort: true,
                    supports_fast_mode: true,
                },
                ModelOption {
                    value: "haiku".into(),
                    resolved_model: Some("claude-haiku-4-5".into()),
                    display_name: "Haiku".into(),
                    description: "Fastest for quick answers".into(),
                    supports_effort: false,
                    supports_fast_mode: false,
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

    pub fn set_models(&self, models: Vec<ModelOption>) {
        let mut s = self.state.lock().unwrap();
        s.models = models;
        s.fail_models = None;
    }

    pub fn fail_models(&self, error: Option<&str>) {
        self.state.lock().unwrap().fail_models = error.map(str::to_owned);
    }

    pub fn set_probe_models(&self, results: Vec<ProbeOption>) {
        let mut s = self.state.lock().unwrap();
        s.probe_models = results;
        s.fail_probe_models = None;
    }

    pub fn fail_probe_models(&self, error: Option<&str>) {
        self.state.lock().unwrap().fail_probe_models = error.map(str::to_owned);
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

    /// The sign-in start's answer (`None`: the demo flow).
    pub fn set_oauth_start(&self, answer: Option<Result<OAuthFlow, String>>) {
        self.state.lock().unwrap().oauth_start = answer;
    }

    /// The sign-in complete's answer (`None`: as the route's checks).
    pub fn set_oauth_complete(&self, answer: Option<Result<(), OAuthError>>) {
        self.state.lock().unwrap().oauth_complete = answer;
    }

    /// Holds the sign-in answers until [`Self::release_oauth`].
    pub fn hold_oauth(&self, on: bool) {
        self.state.lock().unwrap().hold_oauth = on;
    }

    /// Lets the held sign-in answers go.
    pub fn release_oauth(&self) {
        let mut s = self.state.lock().unwrap();
        s.hold_oauth = false;
        let (start, complete) = (s.held_start.take(), s.held_complete.take());
        drop(s);
        if let Some((tx, answer)) = start {
            let _ = tx.send(answer);
        }
        if let Some((tx, answer)) = complete {
            let _ = tx.send(answer);
        }
    }

    /// The demo flow.
    pub fn demo_flow() -> OAuthFlow {
        OAuthFlow {
            flow_id: DEMO_FLOW_ID.into(),
            auth_url: claudius_usage::fixture::DEMO_AUTH_URL.into(),
        }
    }

    fn start_answer(s: &State) -> Result<OAuthFlow, String> {
        s.oauth_start
            .clone()
            .unwrap_or_else(|| Ok(Self::demo_flow()))
    }

    pub fn add_workspace(&self, ws: Value) {
        self.store.edit(&mut |l| l.push(ws.clone()));
    }

    pub fn workspaces(&self) -> Vec<Value> {
        self.store.workspaces()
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
        drop(s);
        self.add_workspace(ws.clone());
        ready(Reply::Ok(ws)).boxed()
    }

    fn update(&self, id: &str, patch: Value) -> BoxFuture<'static, bool> {
        self.record(format!("PATCH /api/workspaces/{id}"), patch.clone());
        let mut found = false;
        self.store.edit(&mut |l| {
            let Some(ws) = l.iter_mut().find(|w| has_id(w, id)) else {
                return;
            };
            found = true;
            if let (Some(w), Some(p)) = (ws.as_object_mut(), patch.as_object()) {
                for (k, v) in p {
                    w.insert(k.clone(), v.clone());
                }
            }
        });
        ready(found).boxed()
    }

    fn remove(&self, id: &str) -> BoxFuture<'static, bool> {
        self.record(format!("DELETE /api/workspaces/{id}"), Value::Null);
        let mut removed = false;
        self.store.edit(&mut |l| {
            let before = l.len();
            l.retain(|w| !has_id(w, id));
            removed = l.len() != before;
        });
        ready(removed).boxed()
    }

    fn reorder(&self, ids: &[String]) -> BoxFuture<'static, bool> {
        self.record("POST /api/workspaces/reorder".into(), json!({ "ids": ids }));
        self.store.edit(&mut |l| {
            let next = ids
                .iter()
                .filter_map(|id| l.iter().find(|w| has_id(w, id)).cloned())
                .collect();
            *l = next;
        });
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
        self.store.set_icon(id, &bytes);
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
        let s = self.state.lock().unwrap();
        let out = match &s.fail_models {
            Some(e) => Err(e.clone()),
            None => Ok(s.models.clone()),
        };
        ready(out).boxed()
    }

    fn probe_models(&self) -> BoxFuture<'static, Result<Vec<ProbeOption>, String>> {
        self.record("GET /api/models/probe".into(), Value::Null);
        let s = self.state.lock().unwrap();
        let out = match &s.fail_probe_models {
            Some(e) => Err(e.clone()),
            None => Ok(s.probe_models.clone()),
        };
        ready(out).boxed()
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
        // A preview set by hand wins; else the store's sessions, if it
        // holds any.
        let set = self.state.lock().unwrap().preview.clone();
        ready(set.or_else(|| self.store_preview(id))).boxed()
    }

    fn oauth_start(&self) -> BoxFuture<'static, Result<OAuthFlow, String>> {
        self.record(
            "POST /api/accounts/oauth".into(),
            json!({ "action": "start" }),
        );
        let mut s = self.state.lock().unwrap();
        let answer = Self::start_answer(&s);
        if s.hold_oauth {
            let (tx, rx) = futures::channel::oneshot::channel();
            s.held_start = Some((tx, answer));
            return async move { rx.await.unwrap_or_else(|_| Err("dropped".into())) }.boxed();
        }
        ready(answer).boxed()
    }

    fn oauth_complete(
        &self,
        flow_id: &str,
        code: &str,
        label: &str,
    ) -> BoxFuture<'static, Result<(), OAuthError>> {
        self.record(
            "POST /api/accounts/oauth".into(),
            json!({ "action": "complete", "flowId": flow_id, "code": code, "label": label }),
        );
        let mut s = self.state.lock().unwrap();
        let answer = match &s.oauth_complete {
            Some(a) => a.clone(),
            None if flow_id.is_empty() || code.is_empty() => Err(OAuthError::from(FIELDS_REQUIRED)),
            None => Ok(()),
        };
        if answer.is_ok() {
            s.accounts = true;
        }
        if s.hold_oauth {
            let (tx, rx) = futures::channel::oneshot::channel();
            s.held_complete = Some((tx, answer));
            return async move {
                rx.await
                    .unwrap_or_else(|_| Err(OAuthError::from("dropped")))
            }
            .boxed();
        }
        ready(answer).boxed()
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
