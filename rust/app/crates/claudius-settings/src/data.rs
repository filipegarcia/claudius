//! The page's requests. `TransportSettingsData` sends them through a
//! `Transport` (the in-process engine, or a remote server).

use std::sync::Arc;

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

/// The save's answer: `Ok` when the route said `ok`, else its `error`.
pub fn read_save(res: &Response) -> Result<(), String> {
    if res.ok() {
        return Ok(());
    }
    let text = res.text();
    let error = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|b| b.get("error").and_then(Value::as_str).map(str::to_owned));
    Err(error.unwrap_or_else(|| format!("the settings route answered {}", res.status)))
}

/// Reads the route's `{ scope, settings }` answer: its `settings`.
pub fn read_settings(res: &Response) -> Result<Value, String> {
    if !res.ok() {
        return Err(format!("the settings route answered {}", res.status));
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
        async move {
            let res = res.await?;
            let body: Value = serde_json::from_str(&res.text()).unwrap_or(Value::Null);
            if !res.ok() {
                return Err(body.get("error").and_then(Value::as_str).map_or_else(
                    || format!("the import route answered {}", res.status),
                    str::to_owned,
                ));
            }
            Ok(body)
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
        let res = self.send(save_request(scope, cwd, &settings));
        async move { read_save(&res.await?) }.boxed()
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
    fn the_scopes_are_the_routes_three() {
        let names: Vec<&str> = Scope::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(names, ["user", "project", "local"]);
    }
}
