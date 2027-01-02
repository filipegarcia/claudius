//! The page's requests. `TransportSettingsData` sends them through a
//! `Transport` (the in-process engine, or a remote server).

use std::sync::Arc;

use claudius_core::js_string;
use claudius_core::settings_patch::SettingsPatch;
use claudius_transport::{Request, Response, Transport, spawn_read};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

/// A settings scope, as `scope=` names it in `GET /api/settings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    User,
    Project,
    Local,
}

impl Scope {
    /// Every scope, in the order the route answers them (`SCOPES`).
    pub const ALL: [Scope; 3] = [Scope::User, Scope::Project, Scope::Local];

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::User => "user",
            Scope::Project => "project",
            Scope::Local => "local",
        }
    }
}

pub type SettingsFuture<T> = BoxFuture<'static, Result<T, String>>;

/// A save's answer: `Err` says why it didn't land, for the page to word
/// with the file it names ([`SaveFailure::message`]).
pub type SaveFuture = BoxFuture<'static, Result<(), SaveFailure>>;

/// One scope of `GET /api/settings/full`'s answer (`ScopedSettings`,
/// useSettings.ts:8): the file's path as the route reports it (`None` from a
/// source that reports none) and its settings.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopedSettings {
    pub scope: Scope,
    pub path: Option<String>,
    pub settings: Value,
}

/// Why a settings save didn't land (useSettings.ts:69-87).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveFailure {
    /// The route answered with a non-empty `error` string: shown as is.
    Route(String),
    /// The route answered `status` without one.
    Status(u16),
    /// The request got no answer: the rejection's `err.message`.
    Unreachable(String),
}

impl SaveFailure {
    /// The save-error strip's text, naming `file` where the route gave no
    /// message (`settingsRequestFailedMessage`, settings-load-error.ts:74-81).
    pub fn message(&self, file: &str) -> String {
        match self {
            SaveFailure::Route(error) => error.clone(),
            SaveFailure::Status(status) => {
                format!("Not saved: couldn't update {file} (HTTP {status}).")
            }
            SaveFailure::Unreachable(detail) => {
                format!("Not saved: couldn't reach Claudius to update {file} ({detail}).")
            }
        }
    }
}

/// The file a failed save names (`fileFor`, useSettings.ts:63): `scope`'s
/// path as the page's last good read reported it, else `the <scope>
/// settings file`. Only a missing path falls back (`??`).
pub fn file_for(scope: Scope, path: Option<&str>) -> String {
    path.map_or_else(
        || format!("the {} settings file", scope.as_str()),
        str::to_owned,
    )
}

/// A rejected fetch's `err.message`: the transport's page text without its
/// `TypeError: ` (`String(err)` has it, `err.message` doesn't).
pub fn fetch_message(text: &str) -> String {
    text.strip_prefix("TypeError: ").unwrap_or(text).to_owned()
}

/// The Settings page's reads. `Err` carries the message the page shows.
pub trait SettingsData: Send + Sync + 'static {
    /// The settings file of `scope` for the workspace at `cwd`, as the
    /// route's `settings` object (an empty object when the file is absent).
    fn settings(&self, scope: Scope, cwd: &str) -> SettingsFuture<Value>;
    /// The three scopes for the workspace at `cwd`, with their files' paths,
    /// as the page reads them (`GET /api/settings/full`, useSettings.ts:29-34).
    /// By default each scope's [`SettingsData::settings`], with no path.
    fn scopes(&self, cwd: &str) -> SettingsFuture<Vec<ScopedSettings>> {
        let reads: Vec<_> = Scope::ALL
            .into_iter()
            .map(|scope| {
                self.settings(scope, cwd).map(move |r| {
                    r.map(|settings| ScopedSettings {
                        scope,
                        path: None,
                        settings,
                    })
                })
            })
            .collect();
        futures::future::try_join_all(reads).boxed()
    }
    /// Replaces `scope`'s settings file with `settings` (`PUT /api/settings/full`).
    fn save(&self, scope: Scope, cwd: &str, settings: Value) -> SaveFuture;
    /// The backup bundle as the route sends it (`GET /api/settings/export`):
    /// the JSON text, ready to save as `claudius-backup-<date>.json`.
    fn export_bundle(&self) -> SettingsFuture<Vec<u8>>;
    /// Starts an import of the pasted bundle text (`POST /api/settings/import`);
    /// the answer is the import's progress object (its `state`).
    fn import_bundle(&self, text: String) -> SettingsFuture<Value>;
    /// Merges `patch` into a fresh read of `scope`'s file (`PUT
    /// /api/settings/full` with `{scope, cwd, patch}`, CC 2.1.323).
    fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SaveFuture;
    /// Answers the import paused on workspace `ws_index` (`POST
    /// /api/settings/import/<id>/resolve`); the answer is the next progress.
    fn resolve_import(
        &self,
        import_id: &str,
        ws_index: i64,
        decision: Value,
    ) -> SettingsFuture<Value>;
    /// Drops the import (`DELETE /api/settings/import/<id>`); the steps
    /// already taken stay.
    fn cancel_import(&self, import_id: &str) -> SettingsFuture<()>;
    /// The advisor field's `/api/models` probe: `(authoritative,
    /// fableAccess)` (`advisor::read_models_probe`).
    fn advisor_access(&self) -> SettingsFuture<(bool, bool)>;
}

/// The settings routes, sent through a `Transport`.
pub struct TransportSettingsData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportSettingsData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportSettingsData { transport, rt }
    }

    /// Sends `req` on the runtime: the response, or the rejection's text.
    fn send(&self, req: Request) -> BoxFuture<'static, Result<Response, String>> {
        let t = self.transport.clone();
        let task = self
            .rt
            .spawn(async move { t.fetch(req).await.map_err(|e| e.page_text().to_owned()) });
        async move { task.await.map_err(|e| e.to_string())? }.boxed()
    }

    /// [`Self::send`] for a read: dropping it stops the request.
    fn send_read(&self, req: Request) -> BoxFuture<'static, Result<Response, String>> {
        let t = self.transport.clone();
        let read = spawn_read(&self.rt, async move {
            t.fetch(req).await.map_err(|e| e.page_text().to_owned())
        });
        async move { read.await.map_err(|e| e.to_string())? }.boxed()
    }

    /// Sends a save (useSettings.ts:69-88): a rejection is its `err.message`;
    /// a 2xx head is a save that landed, its body never read, so one that
    /// breaks off after the head still counts (U21p13a); any other answer
    /// is read by [`read_save`], or is its status when its body breaks off
    /// (`res.json().catch(() => null)`).
    fn send_save(&self, req: Request) -> SaveFuture {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move {
            let head = t
                .send(req)
                .await
                .map_err(|e| SaveFailure::Unreachable(fetch_message(e.page_text())))?;
            if (200..300).contains(&head.status) {
                return Ok(());
            }
            let status = head.status;
            match head.collect().await {
                Ok(res) => read_save(&res),
                Err(_) => Err(SaveFailure::Status(status)),
            }
        });
        async move {
            task.await
                .map_err(|e| SaveFailure::Unreachable(fetch_message(&e.to_string())))?
        }
        .boxed()
    }
}

/// `GET /api/settings/full`, with `?cwd=<cwd>` unless `cwd` is empty
/// (useSettings.ts:28-29).
pub fn full_request(cwd: &str) -> Request {
    if cwd.is_empty() {
        return Request::get("/api/settings/full");
    }
    Request::get(format!(
        "/api/settings/full?cwd={}",
        encode_uri_component(cwd)
    ))
}

/// The request for `scope` at `cwd`.
pub fn settings_request(scope: Scope, cwd: &str) -> Request {
    Request::get(format!(
        "/api/settings?scope={}&cwd={}",
        scope.as_str(),
        encode_uri_component(cwd)
    ))
}

/// `POST /api/settings/import` with the bundle JSON as the body.
pub fn import_request(text: &str) -> Request {
    Request::post("/api/settings/import")
        .header("content-type", "application/json")
        .body(text.to_owned())
}

/// `GET /api/settings/export`.
pub fn export_request() -> Request {
    Request::get("/api/settings/export")
}

/// `PUT /api/settings/full` with `{ scope, cwd, settings }`.
pub fn save_request(scope: Scope, cwd: &str, settings: &Value) -> Request {
    let body = json!({ "scope": scope.as_str(), "cwd": cwd, "settings": settings });
    Request::new("PUT", "/api/settings/full").json(js_string::stringify(&body))
}

/// `PUT /api/settings/full` with `{ scope, cwd, patch }` (useSettings.ts:61).
pub fn patch_request(scope: Scope, cwd: &str, patch: &SettingsPatch) -> Request {
    let body = json!({ "scope": scope.as_str(), "cwd": cwd, "patch": patch.to_json() });
    Request::new("PUT", "/api/settings/full").json(js_string::stringify(&body))
}

/// `POST /api/settings/import/<id>/resolve` with `{ wsIndex, decision }`
/// (BackupSection.tsx `handleResolve`; the id as the TS interpolates it).
pub fn resolve_request(import_id: &str, ws_index: i64, decision: &Value) -> Request {
    let body = json!({ "wsIndex": ws_index, "decision": decision });
    Request::post(format!("/api/settings/import/{import_id}/resolve"))
        .header("content-type", "application/json")
        .body(body.to_string())
}

/// `DELETE /api/settings/import/<id>` (BackupSection.tsx `handleCancelImport`).
pub fn cancel_request(import_id: &str) -> Request {
    Request::new("DELETE", format!("/api/settings/import/{import_id}"))
}

/// `GET /api/models` (the advisor field's probe, page.tsx:2610).
pub fn models_request() -> Request {
    Request::get("/api/models")
}

/// An import route's answer: its progress, or its `error` (`HTTP <status>`
/// without one, as BackupSection.tsx reads it).
pub fn read_progress(res: &Response) -> Result<Value, String> {
    let body: Value = res.read_json().unwrap_or(Value::Null);
    if !res.ok() {
        return Err(body
            .get("error")
            .and_then(Value::as_str)
            .map_or_else(|| format!("HTTP {}", res.status), str::to_owned));
    }
    Ok(body)
}

/// The save's answer (useSettings.ts:79-87): `Ok` when the route answered
/// ok, else its non-empty `error` string, or its status when it gave none
/// (a body that isn't JSON included).
pub fn read_save(res: &Response) -> Result<(), SaveFailure> {
    if res.ok() {
        return Ok(());
    }
    let error = res
        .read_json()
        .ok()
        .and_then(|b| b.get("error").and_then(Value::as_str).map(str::to_owned))
        .filter(|s| !s.is_empty());
    Err(error.map_or(SaveFailure::Status(res.status), SaveFailure::Route))
}

/// Reads `GET /api/settings/full`'s `{ cwd, scopes }` answer
/// (useSettings.ts:30-37): each scope's path and settings (a missing or
/// `null` `settings` is `{}`, as the page reads `active?.settings ?? {}`),
/// the first entry of a scope only (`scopes.find`). A failure reads `HTTP
/// <status>` for the header.
pub fn read_full(res: &Response) -> Result<Vec<ScopedSettings>, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    // A save sends back the siblings of what was edited.
    let body = res
        .read_json_lone()
        .map_err(|e| format!("JSON.parse: {e}"))?;
    let entries = body
        .get("scopes")
        .and_then(Value::as_array)
        .ok_or_else(|| "the settings route answered without `scopes`".to_owned())?;
    let mut out: Vec<ScopedSettings> = Vec::new();
    for entry in entries {
        let Some(scope) = entry
            .get("scope")
            .and_then(Value::as_str)
            .and_then(|name| Scope::ALL.into_iter().find(|s| s.as_str() == name))
        else {
            continue;
        };
        if out.iter().any(|s| s.scope == scope) {
            continue;
        }
        let settings = match entry.get("settings") {
            None | Some(Value::Null) => serde_json::json!({}),
            Some(v) => v.clone(),
        };
        out.push(ScopedSettings {
            scope,
            path: entry.get("path").and_then(Value::as_str).map(str::to_owned),
            settings,
        });
    }
    Ok(out)
}

/// Reads the route's `{ scope, settings }` answer: its `settings`. A
/// failure reads `HTTP <status>`, as `useSettings` words it (useSettings.ts:27)
/// for the header.
pub fn read_settings(res: &Response) -> Result<Value, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    // A save sends back the siblings of what was edited.
    let body = res
        .read_json_lone()
        .map_err(|e| format!("JSON.parse: {e}"))?;
    body.get("settings")
        .cloned()
        .ok_or_else(|| "the settings route answered without `settings`".to_owned())
}

impl SettingsData for TransportSettingsData {
    fn import_bundle(&self, text: String) -> SettingsFuture<Value> {
        let res = self.send(import_request(&text));
        async move { read_progress(&res.await?) }.boxed()
    }

    fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SaveFuture {
        self.send_save(patch_request(scope, cwd, &patch))
    }

    fn resolve_import(
        &self,
        import_id: &str,
        ws_index: i64,
        decision: Value,
    ) -> SettingsFuture<Value> {
        let res = self.send(resolve_request(import_id, ws_index, &decision));
        async move { read_progress(&res.await?) }.boxed()
    }

    fn cancel_import(&self, import_id: &str) -> SettingsFuture<()> {
        // `.catch(() => {})`: the dialog closes whatever the route says.
        let res = self.send(cancel_request(import_id));
        async move {
            let _ = res.await;
            Ok(())
        }
        .boxed()
    }

    fn advisor_access(&self) -> SettingsFuture<(bool, bool)> {
        let res = self.send(models_request());
        async move {
            let res = res.await?;
            if !res.ok() {
                return Ok((false, false));
            }
            let body: Value = res.read_json().unwrap_or(Value::Null);
            Ok(crate::advisor::read_models_probe(&body))
        }
        .boxed()
    }

    fn export_bundle(&self) -> SettingsFuture<Vec<u8>> {
        let res = self.send(export_request());
        async move {
            let res = res.await?;
            if !res.ok() {
                return Err(format!("the export route answered {}", res.status));
            }
            Ok(res.text().into_bytes())
        }
        .boxed()
    }

    fn settings(&self, scope: Scope, cwd: &str) -> SettingsFuture<Value> {
        let res = self.send_read(settings_request(scope, cwd));
        async move { read_settings(&res.await?) }.boxed()
    }

    fn save(&self, scope: Scope, cwd: &str, settings: Value) -> SaveFuture {
        self.send_save(save_request(scope, cwd, &settings))
    }

    fn scopes(&self, cwd: &str) -> SettingsFuture<Vec<ScopedSettings>> {
        // A rejection is its `err.message` in the header (useSettings.ts:39-42).
        let res = self.send(full_request(cwd));
        async move { read_full(&res.await.map_err(|e| fetch_message(&e))?) }.boxed()
    }
}

/// `encodeURIComponent`: every byte outside the unreserved set, as `%XX`.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use claudius_transport::{BodyStream, StreamResponse, TransportError};

    #[test]
    fn the_request_names_the_scope_and_encodes_the_cwd() {
        let req = settings_request(Scope::Project, "/Users/me/my repo");
        assert_eq!(
            req.url,
            "/api/settings?scope=project&cwd=%2FUsers%2Fme%2Fmy%20repo"
        );
    }

    #[test]
    fn encoding_matches_encode_uri_component() {
        assert_eq!(encode_uri_component("a b/c?d=é"), "a%20b%2Fc%3Fd%3D%C3%A9");
        assert_eq!(encode_uri_component("-_.!~*'()"), "-_.!~*'()");
    }

    #[test]
    fn the_save_puts_the_scope_the_cwd_and_the_settings() {
        let req = save_request(Scope::User, "/w", &json!({ "model": "opus" }));
        assert_eq!(req.method, "PUT");
        assert_eq!(req.url, "/api/settings/full");
        let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
        assert_eq!(
            body,
            json!({ "scope": "user", "cwd": "/w", "settings": { "model": "opus" } })
        );
    }

    #[test]
    fn the_export_is_a_get_of_the_bundle_route() {
        let req = export_request();
        assert_eq!(req.method, "GET");
        assert_eq!(req.url, "/api/settings/export");
    }

    #[test]
    fn the_import_posts_the_bundle_as_json() {
        let req = import_request("{\"version\":1}");
        assert_eq!(req.method, "POST");
        assert_eq!(req.url, "/api/settings/import");
        assert_eq!(req.body.as_deref(), Some("{\"version\":1}".as_bytes()));
    }

    #[test]
    fn a_patch_save_puts_the_scope_the_cwd_and_the_patch() {
        let mut set = serde_json::Map::new();
        set.insert("theme".into(), json!("light"));
        let patch = SettingsPatch {
            set,
            unset: vec!["model".into()],
            base: None,
        };
        let req = patch_request(Scope::Project, "/w", &patch);
        assert_eq!(req.method, "PUT");
        assert_eq!(req.url, "/api/settings/full");
        let text = String::from_utf8(req.body.clone().unwrap().to_vec()).unwrap();
        assert_eq!(
            text,
            r#"{"scope":"project","cwd":"/w","patch":{"set":{"theme":"light"},"unset":["model"]}}"#
        );
    }

    #[test]
    fn resolve_posts_the_index_and_the_decision() {
        let req = resolve_request("imp-1", 2, &json!({ "kind": "skip" }));
        assert_eq!(req.method, "POST");
        assert_eq!(req.url, "/api/settings/import/imp-1/resolve");
        let text = String::from_utf8(req.body.clone().unwrap().to_vec()).unwrap();
        assert_eq!(text, r#"{"wsIndex":2,"decision":{"kind":"skip"}}"#);
        let cancel = cancel_request("imp-1");
        assert_eq!(cancel.method, "DELETE");
        assert_eq!(cancel.url, "/api/settings/import/imp-1");
        assert_eq!(models_request().url, "/api/models");
    }

    #[test]
    fn the_scopes_are_the_routes_three() {
        let names: Vec<&str> = Scope::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(names, ["user", "project", "local"]);
    }

    fn res(status: u16, body: &str) -> Response {
        Response {
            status,
            headers: Default::default(),
            body: body.as_bytes().to_vec().into(),
        }
    }

    const USER_FILE: &str = "/Users/me/.claude/settings.json";

    /// U21p13 (a): a refusal with no `error` of its own reads as
    /// `settingsRequestFailedMessage(fileFor(scope), { status })`
    /// (useSettings.ts:79-85, settings-load-error.ts:78).
    #[test]
    fn a_save_refused_without_an_error_names_the_file_and_the_status() {
        let failure = read_save(&res(500, "Internal Server Error")).unwrap_err();
        assert_eq!(failure, SaveFailure::Status(500));
        assert_eq!(
            failure.message(USER_FILE),
            "Not saved: couldn't update /Users/me/.claude/settings.json (HTTP 500)."
        );
        // `typeof body?.error === "string" && body.error`: an empty, a
        // non-string or a missing `error`, or a body that isn't an object.
        for body in [r#"{"error":""}"#, r#"{"error":5}"#, "{}", "null", "[]", ""] {
            assert_eq!(
                read_save(&res(503, body)),
                Err(SaveFailure::Status(503)),
                "{body}"
            );
        }
        // The route's own message is the strip, the file named by it.
        let error =
            "Not saved: couldn't write /w/.claude/settings.json \u{2014} disk full (ENOSPC).";
        let body = json!({ "error": error }).to_string();
        let failure = read_save(&res(500, &body)).unwrap_err();
        assert_eq!(failure.message(USER_FILE), error);
        assert_eq!(read_save(&res(200, r#"{"ok":true}"#)), Ok(()));
        assert_eq!(read_save(&res(204, "")), Ok(()));
    }

    /// U21p13: a rejected save names the file too, with the rejection's
    /// `err.message` (`Failed to fetch`, not `String(err)`).
    #[test]
    fn a_rejected_save_names_the_file_and_the_error_message() {
        let detail = fetch_message(claudius_transport::FAILED_TO_FETCH);
        assert_eq!(detail, "Failed to fetch");
        assert_eq!(
            fetch_message(claudius_transport::BODY_NETWORK_ERROR),
            "network error"
        );
        assert_eq!(
            SaveFailure::Unreachable(detail).message(USER_FILE),
            "Not saved: couldn't reach Claudius to update /Users/me/.claude/settings.json (Failed to fetch)."
        );
    }

    /// U21p13 (b): `fileFor` (useSettings.ts:63) names the path the read
    /// reported, never a guessed `~/.claude/settings.json`; with none, the
    /// scope's words. Only a missing path falls back (`??`).
    #[test]
    fn the_file_named_is_the_reported_path_else_the_scopes_words() {
        assert_eq!(file_for(Scope::User, Some(USER_FILE)), USER_FILE);
        assert_eq!(file_for(Scope::User, None), "the user settings file");
        assert_eq!(file_for(Scope::Project, None), "the project settings file");
        assert_eq!(file_for(Scope::Local, None), "the local settings file");
        assert_eq!(file_for(Scope::Local, Some("")), "");
    }

    /// Answers every request with `status` and a body that breaks off
    /// after `chunk` (a server dropping the connection mid-body), or
    /// rejects it with `reject`.
    struct BreaksOff {
        status: u16,
        chunk: &'static str,
        reject: Option<TransportError>,
    }

    impl Transport for BreaksOff {
        fn send<'a, 'b>(
            &'a self,
            _: Request,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<StreamResponse, TransportError>>
                    + Send
                    + 'b,
            >,
        >
        where
            'a: 'b,
            Self: 'b,
        {
            let answer = match &self.reject {
                Some(e) => Err(e.clone()),
                None => Ok(StreamResponse {
                    status: self.status,
                    headers: Default::default(),
                    body: breaks_off(self.chunk),
                }),
            };
            Box::pin(async move { answer })
        }

        fn shared(&self) -> Arc<dyn Transport> {
            unreachable!("no event source here")
        }
    }

    fn breaks_off(chunk: &str) -> BodyStream {
        let bytes = res(200, chunk).body;
        Box::pin(futures::stream::iter(vec![
            Ok(bytes),
            Err(TransportError::Body("connection reset".into())),
        ]))
    }

    /// U21p13a: `useSettings.save` (useSettings.ts:69-88) never reads a 2xx's
    /// body, so one that breaks off after the head is a save that landed;
    /// a refusal's body that breaks off is `res.json().catch(() => null)`,
    /// the status message; a rejection is its `err.message`.
    #[test]
    fn a_save_whose_body_breaks_off_counts_by_its_status() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let save = |status: u16, chunk: &'static str, reject: Option<TransportError>| {
            let t = Arc::new(BreaksOff {
                status,
                chunk,
                reject,
            });
            let data = TransportSettingsData::new(t, rt.handle().clone());
            let mut set = serde_json::Map::new();
            set.insert("model".into(), json!("opus"));
            let patch = SettingsPatch {
                set,
                unset: vec![],
                base: None,
            };
            let patched = rt.block_on(data.save_patch(Scope::User, "/w", patch.clone()));
            let whole = rt.block_on(data.save(Scope::User, "/w", json!({ "model": "opus" })));
            assert_eq!(patched, whole, "{status} {chunk:?}");
            patched
        };
        assert_eq!(save(200, r#"{"ok":tr"#, None), Ok(()));
        assert_eq!(save(204, "", None), Ok(()));
        assert_eq!(
            save(500, r#"{"error":"Not saved: disk"#, None),
            Err(SaveFailure::Status(500))
        );
        // Even a whole `error` before the break: `res.json()` rejects.
        assert_eq!(
            save(500, r#"{"error":"disk full"}"#, None),
            Err(SaveFailure::Status(500))
        );
        assert_eq!(
            save(200, "", Some(TransportError::Network("refused".into()))),
            Err(SaveFailure::Unreachable("Failed to fetch".into()))
        );
    }

    #[test]
    fn the_page_reads_every_scope_with_one_get() {
        let req = full_request("/Users/me/my repo");
        assert_eq!(req.method, "GET");
        assert_eq!(req.url, "/api/settings/full?cwd=%2FUsers%2Fme%2Fmy%20repo");
        // `cwd ? `?cwd=…` : ""`.
        assert_eq!(full_request("").url, "/api/settings/full");
    }

    #[test]
    fn the_full_read_gives_each_scopes_path_and_settings() {
        let body = json!({
            "cwd": "/Users/me/project",
            "scopes": [
                { "scope": "user", "path": USER_FILE, "settings": { "model": "opus" } },
                { "scope": "project", "path": "/Users/me/project/.claude/settings.json", "settings": null },
                { "scope": "local", "settings": {} },
                { "scope": "user", "path": "/elsewhere", "settings": {} },
                { "scope": "managed", "path": "/x", "settings": {} },
            ],
        });
        let read = read_full(&res(200, &format!("\u{feff}{body}"))).unwrap();
        assert_eq!(
            read,
            vec![
                ScopedSettings {
                    scope: Scope::User,
                    path: Some(USER_FILE.into()),
                    settings: json!({ "model": "opus" }),
                },
                ScopedSettings {
                    scope: Scope::Project,
                    path: Some("/Users/me/project/.claude/settings.json".into()),
                    settings: json!({}),
                },
                ScopedSettings {
                    scope: Scope::Local,
                    path: None,
                    settings: json!({}),
                },
            ]
        );
        assert_eq!(read_full(&res(500, "{}")), Err("HTTP 500".into()));
        assert_eq!(
            read_full(&res(400, r#"{"error":"unknown cwd"}"#)),
            Err("HTTP 400".into())
        );
        assert!(read_full(&res(200, "{}")).is_err());
    }
}
