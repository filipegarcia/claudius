//! What the workspace dialogs read and write, as the [`WorkspacesData`]
//! trait: one method per `fetch` the TS makes, each answering what the TS
//! reads out of the response.
//!
//! | Method | Request | TS |
//! |---|---|---|
//! | [`WorkspacesData::create`] | `POST /api/workspaces` | `useWorkspaces.create` |
//! | [`WorkspacesData::update`] | `PATCH /api/workspaces/<id>` | `update` (`res.ok`) |
//! | [`WorkspacesData::remove`] | `DELETE /api/workspaces/<id>` | `remove` (`res.ok`) |
//! | [`WorkspacesData::reorder`] | `POST /api/workspaces/reorder` | `reorder` (`res.ok`) |
//! | [`WorkspacesData::upload_icon`] | `POST /api/workspaces/<id>/icon`, then `PATCH` the icon | `uploadIcon` |
//! | [`WorkspacesData::list_dirs`] | `GET /api/fs/dirs?path=&ack=1` | DirectoryPicker.tsx:189 |
//! | [`WorkspacesData::create_dir`] | `POST /api/fs/dirs` | DirectoryPicker.tsx:314 |
//! | [`WorkspacesData::agent_names`] | `GET /api/agents?cwd=` | WorkspaceForm.tsx:201 |
//! | [`WorkspacesData::models`] | `GET /api/models` | ModelPicker (`source="global"`) |
//! | [`WorkspacesData::has_accounts`] | `GET /api/accounts` | WelcomeSplash.tsx:43 |
//! | [`WorkspacesData::move_preview`] | `GET /api/workspaces/<id>/move-sessions` | workspace/page.tsx:189 (U25) |
//! | [`WorkspacesData::oauth_start`] | `POST /api/accounts/oauth` `{action: "start"}` | WelcomeSplash.tsx:55 |
//! | [`WorkspacesData::oauth_complete`] | `POST /api/accounts/oauth` `{action: "complete", flowId, code, label}` | WelcomeSplash.tsx:77 |
//!
//! The sign-in sends the Account page's requests
//! (`claudius_usage::data::request`), read as the welcome page reads them
//! ([`read_oauth_start`], [`read_oauth_complete`]: no status check on the
//! start, `"Sign-in failed"` for a refusal without an `error`).
//!
//! [`TransportWorkspacesData`] sends them through a [`Transport`];
//! [`crate::fixture::FixtureWorkspacesData`] answers from memory (and never
//! reads the disk).

use std::sync::Arc;

use base64::Engine as _;
use claudius_agent::js;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

use crate::form::{Reply, SubmitInput, agent_names_from_json};
use crate::move_sessions::PreviewCounts;
use crate::types::{DirsReply, ModelOption, ProbeOption};
use crate::welcome::{OAuthError, OAuthFlow, SIGN_IN_FAILED};

/// The dialogs' requests (see the module docs).
pub trait WorkspacesData: Send + Sync + 'static {
    /// `create`: the new workspace, or `err.error ?? HTTP <status>`.
    fn create(&self, input: &SubmitInput) -> BoxFuture<'static, Reply<Value>>;
    /// `update(id, patch)`: `res.ok` (a rejection counts as not ok).
    fn update(&self, id: &str, patch: Value) -> BoxFuture<'static, bool>;
    fn remove(&self, id: &str) -> BoxFuture<'static, bool>;
    fn reorder(&self, ids: &[String]) -> BoxFuture<'static, bool>;
    /// `uploadIcon(id, file)`: the POST's `res.ok`; on success the icon is
    /// patched to `{kind: "image", ext}` before this answers.
    fn upload_icon(&self, id: &str, bytes: Vec<u8>) -> BoxFuture<'static, bool>;
    /// `GET /api/fs/dirs`: the listing or `needsAck`, or the error's message.
    fn list_dirs(
        &self,
        path: Option<&str>,
        ack: bool,
    ) -> BoxFuture<'static, Result<DirsReply, String>>;
    /// `POST /api/fs/dirs`: the new folder's path, or the error's message.
    fn create_dir(&self, parent: &str, name: &str) -> BoxFuture<'static, Result<String, String>>;
    /// The agents' names under `cwd` (`None`: not ok, or failed).
    fn agent_names(&self, cwd: &str) -> BoxFuture<'static, Option<Vec<String>>>;
    /// The sessionless model list (`Err`: the picker's error line).
    fn models(&self) -> BoxFuture<'static, Result<Vec<ModelOption>, String>>;
    /// Live-probed versioned model IDs for "More models" (`GET /api/models/probe`).
    fn probe_models(&self) -> BoxFuture<'static, Result<Vec<ProbeOption>, String>>;
    /// Whether any account is configured.
    fn has_accounts(&self) -> BoxFuture<'static, bool>;
    /// The move-sessions preview (`None`: not ok, or failed).
    fn move_preview(&self, id: &str) -> BoxFuture<'static, Option<PreviewCounts>>;
    /// The welcome page's sign-in start: the flow, or the message it shows.
    fn oauth_start(&self) -> BoxFuture<'static, Result<OAuthFlow, String>>;
    /// The welcome page's sign-in complete: done, or the error (with optional
    /// `appealUrl` for on-hold accounts, CC 2.1.330).
    fn oauth_complete(
        &self,
        flow_id: &str,
        code: &str,
        label: &str,
    ) -> BoxFuture<'static, Result<(), OAuthError>>;
}

/// `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `URLSearchParams.toString()`.
pub fn search_params(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| {
        let mut o = String::new();
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                    o.push(char::from(b))
                }
                b' ' => o.push('+'),
                _ => o.push_str(&format!("%{b:02X}")),
            }
        }
        o
    };
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Every request the trait sends, for the transport and the tests.
pub mod request {
    use super::*;

    fn json_req(method: &str, url: String, body: &Value) -> Request {
        Request::new(method, url)
            .header("Content-Type", "application/json")
            .body(js::stringify(body))
    }

    pub fn create(input: &SubmitInput) -> Request {
        json_req("POST", "/api/workspaces".into(), &input.to_json())
    }

    pub fn update(id: &str, patch: &Value) -> Request {
        json_req("PATCH", format!("/api/workspaces/{id}"), patch)
    }

    pub fn remove(id: &str) -> Request {
        Request::new("DELETE", format!("/api/workspaces/{id}"))
    }

    pub fn reorder(ids: &[String]) -> Request {
        json_req(
            "POST",
            "/api/workspaces/reorder".into(),
            &json!({ "ids": ids }),
        )
    }

    /// `{data: <base64>}` (the data URL's payload).
    pub fn upload_icon(id: &str, bytes: &[u8]) -> Request {
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        json_req(
            "POST",
            format!("/api/workspaces/{id}/icon"),
            &json!({ "data": data }),
        )
    }

    /// `` `/api/fs/dirs?${params}` ``: `path` when set, then `ack=1`.
    pub fn list_dirs(path: Option<&str>, ack: bool) -> Request {
        let mut pairs = Vec::new();
        if let Some(p) = path {
            pairs.push(("path", p));
        }
        if ack {
            pairs.push(("ack", "1"));
        }
        Request::get(format!("/api/fs/dirs?{}", search_params(&pairs)))
    }

    pub fn create_dir(parent: &str, name: &str) -> Request {
        json_req(
            "POST",
            "/api/fs/dirs".into(),
            &json!({ "parent": parent, "name": name }),
        )
    }

    pub fn agents(cwd: &str) -> Request {
        Request::get(format!("/api/agents?cwd={}", encode_uri_component(cwd)))
    }

    pub fn models() -> Request {
        Request::get("/api/models")
    }

    pub fn probe_models() -> Request {
        Request::get("/api/models/probe")
    }

    pub fn accounts() -> Request {
        Request::get("/api/accounts")
    }

    pub fn move_preview(id: &str) -> Request {
        Request::get(format!("/api/workspaces/{id}/move-sessions"))
    }
}

/// `await res.json()`: `JSON.parse` of the body, or V8's message.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    js::json_parse(text)
}

/// `(await res.json().catch(() => ({}))).error ?? fallback`, as a message
/// (`new Error(x)` stringifies a non-string `x`).
fn error_or(res: &Response, fallback: String) -> String {
    match res_json(res).ok().as_ref().and_then(|v| v.get("error")) {
        None | Some(Value::Null) => fallback,
        Some(e) => js::to_string(Some(e)),
    }
}

/// `create`'s read (useWorkspaces.ts:218-225).
pub fn read_create(res: &Response) -> Reply<Value> {
    if !res.ok() {
        return Reply::Failed(error_or(res, format!("HTTP {}", res.status)));
    }
    match res_json(res) {
        Ok(v) => Reply::Ok(v),
        Err(e) => Reply::Rejected(e),
    }
}

/// The picker's read (DirectoryPicker.tsx:190-195).
pub fn read_dirs(res: &Response) -> Result<DirsReply, String> {
    if !res.ok() {
        return Err(error_or(res, format!("HTTP {}", res.status)));
    }
    res_json(res).map(|v| DirsReply::from_json(&v))
}

/// The create-folder read (DirectoryPicker.tsx:319-323): `{path}`.
pub fn read_create_dir(res: &Response) -> Result<String, String> {
    if !res.ok() {
        return Err(error_or(res, format!("HTTP {}", res.status)));
    }
    let v = res_json(res)?;
    Ok(js::to_string(v.get("path")))
}

/// The model list's read (ModelPicker.tsx:286-297).
pub fn read_models(res: &Response) -> Result<Vec<ModelOption>, String> {
    if !res.ok() {
        return Err(error_or(res, format!("HTTP {}", res.status)));
    }
    let v = res_json(res)?;
    match v.get("models") {
        Some(Value::Array(_)) => Ok(ModelOption::list_from_json(&v)),
        _ => Ok(Vec::new()),
    }
}

/// The "More models" probe read (ModelPicker.tsx:343-351).
pub fn read_probe_models(res: &Response) -> Result<Vec<ProbeOption>, String> {
    if !res.ok() {
        return Err(error_or(res, format!("HTTP {}", res.status)));
    }
    let v = res_json(res)?;
    Ok(ProbeOption::list_from_json(&v))
}

/// `startLogin`'s read (WelcomeSplash.tsx:60-64): `await res.json()` with
/// no status check, then `flow.authUrl` (which throws on a `null` body).
pub fn read_oauth_start(res: &Response) -> Result<OAuthFlow, String> {
    let flow = res_json(res)?;
    if flow.is_null() {
        return Err("Cannot read properties of null (reading 'authUrl')".into());
    }
    Ok(serde_json::from_value(flow).unwrap_or_default())
}

/// `completeLogin`'s read (WelcomeSplash.tsx:90-94): `await res.json()`,
/// then a refusal records `typeof data.appealUrl === "string" ? data.appealUrl
/// : null` and throws `data.error ?? "Sign-in failed"` (reading `.error` off a
/// `null` body throws itself).
pub fn read_oauth_complete(res: &Response) -> Result<(), OAuthError> {
    let data = res_json(res).map_err(OAuthError::from)?;
    if res.ok() {
        return Ok(());
    }
    if data.is_null() {
        return Err(OAuthError::from(
            "Cannot read properties of null (reading 'error')",
        ));
    }
    let message = match data.get("error") {
        None | Some(Value::Null) => SIGN_IN_FAILED.to_owned(),
        Some(e) => js::to_string(Some(e)),
    };
    let appeal_url = data
        .get("appealUrl")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Err(OAuthError {
        message,
        appeal_url,
    })
}

/// A rejected fetch's `err.message` (the transport's page text without
/// `TypeError: `).
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`WorkspacesData`] over a [`Transport`], its futures run on the
/// engine's runtime.
pub struct TransportWorkspacesData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportWorkspacesData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportWorkspacesData { transport, rt }
    }

    fn send(&self, req: Request) -> BoxFuture<'static, Result<Response, String>> {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move {
            t.fetch(req)
                .await
                .map_err(|e| rejection_message(e.page_text()))
        });
        async move { task.await.map_err(|e| e.to_string())? }.boxed()
    }

    fn ok(&self, req: Request) -> BoxFuture<'static, bool> {
        let res = self.send(req);
        async move { res.await.is_ok_and(|r| r.ok()) }.boxed()
    }
}

impl WorkspacesData for TransportWorkspacesData {
    fn create(&self, input: &SubmitInput) -> BoxFuture<'static, Reply<Value>> {
        let res = self.send(request::create(input));
        async move {
            match res.await {
                Ok(r) => read_create(&r),
                Err(e) => Reply::Rejected(e),
            }
        }
        .boxed()
    }

    fn update(&self, id: &str, patch: Value) -> BoxFuture<'static, bool> {
        self.ok(request::update(id, &patch))
    }

    fn remove(&self, id: &str) -> BoxFuture<'static, bool> {
        self.ok(request::remove(id))
    }

    fn reorder(&self, ids: &[String]) -> BoxFuture<'static, bool> {
        self.ok(request::reorder(ids))
    }

    fn upload_icon(&self, id: &str, bytes: Vec<u8>) -> BoxFuture<'static, bool> {
        let post = self.send(request::upload_icon(id, &bytes));
        let t = self.transport.clone();
        let rt = self.rt.clone();
        let id = id.to_owned();
        async move {
            let Ok(res) = post.await else {
                return false;
            };
            if !res.ok() {
                return false;
            }
            // `ext ?? "png"`, then `update(id, {icon: {kind: "image", ext}})`.
            let ext = res_json(&res)
                .ok()
                .and_then(|v| v.get("ext").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_else(|| "png".into());
            let patch = json!({ "icon": { "kind": "image", "ext": ext } });
            let req = request::update(&id, &patch);
            let _ = rt.spawn(async move { t.fetch(req).await }).await;
            true
        }
        .boxed()
    }

    fn list_dirs(
        &self,
        path: Option<&str>,
        ack: bool,
    ) -> BoxFuture<'static, Result<DirsReply, String>> {
        let res = self.send(request::list_dirs(path, ack));
        async move { read_dirs(&res.await?) }.boxed()
    }

    fn create_dir(&self, parent: &str, name: &str) -> BoxFuture<'static, Result<String, String>> {
        let res = self.send(request::create_dir(parent, name));
        async move { read_create_dir(&res.await?) }.boxed()
    }

    fn agent_names(&self, cwd: &str) -> BoxFuture<'static, Option<Vec<String>>> {
        let res = self.send(request::agents(cwd));
        async move {
            let r = res.await.ok().filter(Response::ok)?;
            res_json(&r).ok().map(|v| agent_names_from_json(&v))
        }
        .boxed()
    }

    fn models(&self) -> BoxFuture<'static, Result<Vec<ModelOption>, String>> {
        let res = self.send(request::models());
        async move { read_models(&res.await?) }.boxed()
    }

    fn probe_models(&self) -> BoxFuture<'static, Result<Vec<ProbeOption>, String>> {
        let res = self.send(request::probe_models());
        async move { read_probe_models(&res.await?) }.boxed()
    }

    fn has_accounts(&self) -> BoxFuture<'static, bool> {
        let res = self.send(request::accounts());
        async move {
            let body = match res.await {
                Ok(r) => res_json(&r).ok(),
                Err(_) => None,
            };
            crate::welcome::has_accounts(body.as_ref())
        }
        .boxed()
    }

    fn move_preview(&self, id: &str) -> BoxFuture<'static, Option<PreviewCounts>> {
        let res = self.send(request::move_preview(id));
        async move {
            let r = res.await.ok().filter(Response::ok)?;
            res_json(&r).ok().map(|v| PreviewCounts::from_json(&v))
        }
        .boxed()
    }

    fn oauth_start(&self) -> BoxFuture<'static, Result<OAuthFlow, String>> {
        let res = self.send(claudius_usage::data::request::oauth_start());
        async move { read_oauth_start(&res.await?) }.boxed()
    }

    fn oauth_complete(
        &self,
        flow_id: &str,
        code: &str,
        label: &str,
    ) -> BoxFuture<'static, Result<(), OAuthError>> {
        let res = self.send(claudius_usage::data::request::oauth_complete(
            flow_id, code, label,
        ));
        async move { read_oauth_complete(&res.await.map_err(OAuthError::from)?) }.boxed()
    }
}
