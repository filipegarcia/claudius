//! The page's requests. `TransportSettingsData` sends them through a
//! `Transport` (the in-process engine, or a remote server).

use std::sync::Arc;

use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::Value;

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
    fn settings(&self, scope: Scope, cwd: &str) -> SettingsFuture<Value> {
        let res = self.send(settings_request(scope, cwd));
        async move { read_settings(&res.await?) }.boxed()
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
    fn the_scopes_are_the_routes_three() {
        let names: Vec<&str> = Scope::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(names, ["user", "project", "local"]);
    }
}
