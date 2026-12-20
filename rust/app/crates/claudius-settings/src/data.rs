//! The page's requests. `TransportSettingsData` sends them through a
//! `Transport` (the in-process engine, or a remote server).

use std::sync::Arc;

use claudius_core::settings_patch::SettingsPatch;
use claudius_transport::{Request, Response, Transport};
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

/// The Settings page's reads. `Err` carries the message the page shows.
pub trait SettingsData: Send + Sync + 'static {
    /// The settings file of `scope` for the workspace at `cwd`, as the
    /// route's `settings` object (an empty object when the file is absent).
    fn settings(&self, scope: Scope, cwd: &str) -> SettingsFuture<Value>;
    /// Replaces `scope`'s settings file with `settings` (`PUT /api/settings/full`).
    fn save(&self, scope: Scope, cwd: &str, settings: Value) -> SettingsFuture<()>;
    /// The backup bundle as the route sends it (`GET /api/settings/export`):
    /// the JSON text, ready to save as `claudius-backup-<date>.json`.
    fn export_bundle(&self) -> SettingsFuture<Vec<u8>>;
    /// Starts an import of the pasted bundle text (`POST /api/settings/import`);
    /// the answer is the import's progress object (its `state`).
    fn import_bundle(&self, text: String) -> SettingsFuture<Value>;
    /// Merges `patch` into a fresh read of `scope`'s file (`PUT
    /// /api/settings/full` with `{scope, cwd, patch}`, CC 2.1.323).
    fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SettingsFuture<()>;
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

/// `GET /api/settings?scope=<scope>&cwd=<cwd>`, read through a `Transport`.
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
    Request::new("PUT", "/api/settings/full").json(body.to_string())
}

/// `PUT /api/settings/full` with `{ scope, cwd, patch }` (useSettings.ts:61).
pub fn patch_request(scope: Scope, cwd: &str, patch: &SettingsPatch) -> Request {
    let body = json!({ "scope": scope.as_str(), "cwd": cwd, "patch": patch.to_json() });
    Request::new("PUT", "/api/settings/full").json(body.to_string())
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
    let body: Value = serde_json::from_str(&res.text()).unwrap_or(Value::Null);
    if !res.ok() {
        return Err(body
            .get("error")
            .and_then(Value::as_str)
            .map_or_else(|| format!("HTTP {}", res.status), str::to_owned));
    }
    Ok(body)
}

/// The save's answer: `Ok` when the route said `ok`, else its non-empty
/// `error` string, or `"save failed: <status>"` (CC 2.1.327, `useSettings.ts`).
pub fn read_save(res: &Response) -> Result<(), String> {
    if res.ok() {
        return Ok(());
    }
    let text = res.text();
    let error = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|b| b.get("error").and_then(Value::as_str).map(str::to_owned))
        .filter(|s| !s.is_empty());
    Err(error.unwrap_or_else(|| format!("save failed: {}", res.status)))
}

/// Formats a transport-level save rejection naming the settings file
/// (CC 2.1.327, `useSettings.ts`).
pub fn format_transport_save_error(scope: Scope, path: Option<&str>, err: &str) -> String {
    let target = path
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("the {} settings file", scope.as_str()));
    format!("Not saved: couldn't reach Claudius to update {target} ({err}).")
}

/// Reads the route's `{ scope, settings }` answer: its `settings`. A
/// failure reads `HTTP <status>`, as `useSettings` words it (useSettings.ts:27)
/// for the header.
pub fn read_settings(res: &Response) -> Result<Value, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let body: Value = serde_json::from_str(text).map_err(|e| format!("JSON.parse: {e}"))?;
    body.get("settings")
        .cloned()
        .ok_or_else(|| "the settings route answered without `settings`".to_owned())
}

impl SettingsData for TransportSettingsData {
    fn import_bundle(&self, text: String) -> SettingsFuture<Value> {
        let res = self.send(import_request(&text));
        async move { read_progress(&res.await?) }.boxed()
    }

    fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SettingsFuture<()> {
        let path = crate::override_note::default_scope_path(scope, cwd);
        let res = self.send(patch_request(scope, cwd, &patch));
        async move {
            let res = res
                .await
                .map_err(|err| format_transport_save_error(scope, Some(&path), &err))?;
            read_save(&res)
        }
        .boxed()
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
            let body: Value = serde_json::from_str(&res.text()).unwrap_or(Value::Null);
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
        let res = self.send(settings_request(scope, cwd));
        async move { read_settings(&res.await?) }.boxed()
    }

    fn save(&self, scope: Scope, cwd: &str, settings: Value) -> SettingsFuture<()> {
        let path = crate::override_note::default_scope_path(scope, cwd);
        let res = self.send(save_request(scope, cwd, &settings));
        async move {
            let res = res
                .await
                .map_err(|err| format_transport_save_error(scope, Some(&path), &err))?;
            read_save(&res)
        }
        .boxed()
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
}
