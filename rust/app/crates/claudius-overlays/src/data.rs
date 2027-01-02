//! What the overlays read and write, as the [`OverlayData`] trait (the diff
//! overlay reads claudius-git's [`GitData`]: `status` and `diff`).
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`OverlayData::context`] | `GET /api/sessions/<id>/context` (ContextOverlay.tsx:171, SkillsOverlay.tsx:59) | the JSON, or `HTTP <status>` / the fetch's or `res.json()`'s error message |
//! | [`OverlayData::skill_overrides`] | `GET /api/settings/skill-overrides?cwd=` (SkillsOverlay.tsx:75) | `Ok(Some(json))`, `Ok(None)` when not ok, `Err` when the fetch rejected |
//! | [`OverlayData::set_skill_override`] | `POST /api/settings/skill-overrides {cwd, name, value}` (SkillsOverlay.tsx:94) | the ok reply's JSON, else why it wasn't saved |
//! | [`OverlayData::output_styles`] | `GET /api/sessions/<id>/output-style` (OutputStyleOverlay.tsx:30) | [`Fetched`]: raw status + body text (no `r.ok` check) |
//! | [`OverlayData::set_output_style`] | `PATCH /api/sessions/<id>/output-style {outputStyle}` (OutputStyleOverlay.tsx:51) | [`Fetched`]: raw status + body text |
//! | [`OverlayData::worktrees`] | `GET /api/worktrees?cwd=` (WorktreesOverlay.tsx:36-37) | [`Fetched`]: raw status + body text |
//! | [`OverlayData::usage_behaviors`] | `GET /api/sessions/<id>/usage-behaviors` (CostOverlay.tsx:395) | [`Fetched`]: raw status + body text |
//! | [`OverlayData::doctor_files`] | `GET /api/doctor/files` (StatusOverlay.tsx:50) | [`Fetched`]: raw status + body text |
//! | [`OverlayData::session_models`] | `GET /api/sessions/<id>/model` (StatusOverlay.tsx:84) | [`Fetched`]: raw status + body text |
//! | [`OverlayData::git_repos`] | `GET /api/workspaces/<id>/git/repos` (DiffOverlay.tsx:150) | [`Fetched`]: raw status + body text |
//! | [`OverlayData::git_status`] | `GET /api/workspaces/<id>/git/status[?repo=]` (DiffOverlay.tsx:196) | [`Fetched`]: raw status + body text |
//! | [`OverlayData::git_diff`] | `GET /api/workspaces/<id>/git/diff?path=&mode=[&repo=]` (DiffOverlay.tsx:253) | [`Fetched`]: raw status + body text |
//!
//! [`TransportOverlayData`] sends them through a [`Transport`];
//! [`crate::fixture::FixtureOverlayData`] answers from memory.

use std::sync::Arc;

use claudius_git::changes::DiffMode;
use claudius_git::data::GitData;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value, json};

/// `fetch`'s answer: the status and the body text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: String,
}

impl Reply {
    /// A 200 with `body`'s JSON text.
    pub fn json_ok(body: &Value) -> Reply {
        Reply {
            status: 200,
            body: claudius_core::js_string::stringify(body),
        }
    }

    /// `res.ok`.
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// `await res.json()`: the parsed body (the UTF-8 decode drops a
    /// leading BOM), or V8's `SyntaxError` message where it rejects.
    pub fn json(&self) -> Result<Value, String> {
        let text = self.body.strip_prefix('\u{feff}').unwrap_or(&self.body);
        claudius_core::js_string::parse(text)
    }
}

/// A fetch's outcome: the answer, or the rejection as `String(err)`.
pub type Fetched = Result<Reply, String>;

/// `fetch`'s rejection as the page reads it (`String(err)`).
pub const FAILED_TO_FETCH: &str = "TypeError: Failed to fetch";

/// One request the output-style / worktrees overlays make (U10d1a).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayRequest {
    /// OutputStyleOverlay's load (OutputStyleOverlay.tsx:30).
    OutputStyles { session_id: String },
    /// Its `select(style)` (OutputStyleOverlay.tsx:51).
    SetOutputStyle { session_id: String, style: String },
    /// WorktreesOverlay's listing (WorktreesOverlay.tsx:36-37).
    Worktrees { cwd: String },
    /// CostOverlay's usage behaviours (CostOverlay.tsx:395).
    UsageBehaviors { session_id: String },
    /// StatusOverlay's config-file problems & telemetry notices (StatusOverlay.tsx:50).
    DoctorFiles,
    /// StatusOverlay's session model catalog for plan-mode naming (StatusOverlay.tsx:84).
    SessionModels { session_id: String },
    /// DiffOverlay's multi-repo listing (DiffOverlay.tsx:150).
    GitRepos { ws: String },
    /// DiffOverlay's repo-scoped git status (DiffOverlay.tsx:196).
    GitStatus { ws: String, repo: Option<String> },
    /// DiffOverlay's repo-scoped git diff (DiffOverlay.tsx:253).
    GitDiff {
        ws: String,
        path: String,
        mode: DiffMode,
        repo: Option<String>,
    },
}

impl OverlayRequest {
    pub fn method(&self) -> &'static str {
        match self {
            OverlayRequest::SetOutputStyle { .. } => "PATCH",
            _ => "GET",
        }
    }

    /// The URL as the component writes it: the session id through
    /// `encodeURIComponent`, the cwd through `URLSearchParams`.
    pub fn url(&self) -> String {
        match self {
            OverlayRequest::OutputStyles { session_id }
            | OverlayRequest::SetOutputStyle { session_id, .. } => {
                format!("/api/sessions/{}/output-style", uri_component(session_id))
            }
            OverlayRequest::Worktrees { cwd } => format!("/api/worktrees?cwd={}", form_encode(cwd)),
            OverlayRequest::UsageBehaviors { session_id } => {
                format!(
                    "/api/sessions/{}/usage-behaviors",
                    uri_component(session_id)
                )
            }
            OverlayRequest::DoctorFiles => "/api/doctor/files".into(),
            OverlayRequest::SessionModels { session_id } => {
                format!("/api/sessions/{}/model", uri_component(session_id))
            }
            OverlayRequest::GitRepos { ws } => format!("/api/workspaces/{ws}/git/repos"),
            OverlayRequest::GitStatus { ws, repo } => match repo.as_deref() {
                Some(r) if !r.is_empty() => format!(
                    "/api/workspaces/{ws}/git/status?repo={}",
                    encode_uri_component(r)
                ),
                _ => format!("/api/workspaces/{ws}/git/status"),
            },
            OverlayRequest::GitDiff {
                ws,
                path,
                mode,
                repo,
            } => {
                let mut url = format!(
                    "/api/workspaces/{ws}/git/diff?path={}&mode={}",
                    encode_uri_component(path),
                    mode.as_str()
                );
                if let Some(r) = repo.as_deref().filter(|r| !r.is_empty()) {
                    url.push_str("&repo=");
                    url.push_str(&encode_uri_component(r));
                }
                url
            }
        }
    }

    /// `headers: { "content-type": "application/json" }` on the PATCH.
    pub fn headers(&self) -> Vec<(&'static str, &'static str)> {
        match self {
            OverlayRequest::SetOutputStyle { .. } => vec![("content-type", "application/json")],
            _ => Vec::new(),
        }
    }

    /// `JSON.stringify({ outputStyle: style })` on the PATCH.
    pub fn body(&self) -> Option<String> {
        match self {
            OverlayRequest::SetOutputStyle { style, .. } => Some(
                claudius_core::js_string::stringify(&json!({ "outputStyle": style })),
            ),
            _ => None,
        }
    }

    /// Convert to a [`Transport`] [`Request`].
    pub fn to_request(&self) -> Request {
        let mut req = Request::new(self.method(), self.url());
        for (k, v) in self.headers() {
            req = req.header(k, v);
        }
        if let Some(body) = self.body() {
            req = req.body(body);
        }
        req
    }
}

/// The overlays' requests (see the module docs).
pub trait OverlayData: Send + Sync + 'static {
    fn context(&self, session_id: &str) -> BoxFuture<'static, Result<Value, String>>;
    fn skill_overrides(&self, cwd: &str) -> BoxFuture<'static, Result<Option<Value>, String>>;
    fn set_skill_override(
        &self,
        cwd: &str,
        name: &str,
        value: &str,
    ) -> BoxFuture<'static, Result<Value, String>>;
    /// `GET /api/sessions/<id>/output-style`.
    fn output_styles(&self, session_id: &str) -> BoxFuture<'static, Fetched>;
    /// `PATCH /api/sessions/<id>/output-style` with `{ outputStyle }`.
    fn set_output_style(&self, session_id: &str, style: &str) -> BoxFuture<'static, Fetched>;
    /// `GET /api/worktrees?cwd=<cwd>`.
    fn worktrees(&self, cwd: &str) -> BoxFuture<'static, Fetched>;
    /// `GET /api/sessions/<id>/usage-behaviors`.
    fn usage_behaviors(&self, session_id: &str) -> BoxFuture<'static, Fetched>;
    /// `GET /api/doctor/files`.
    fn doctor_files(&self) -> BoxFuture<'static, Fetched>;
    /// `GET /api/sessions/<id>/model`.
    fn session_models(&self, session_id: &str) -> BoxFuture<'static, Fetched>;
    /// `GET /api/workspaces/<ws>/git/repos`.
    fn git_repos(&self, ws: &str) -> BoxFuture<'static, Fetched>;
    /// `GET /api/workspaces/<ws>/git/status[?repo=<repo>]`.
    fn git_status(&self, ws: &str, repo: Option<&str>) -> BoxFuture<'static, Fetched>;
    /// `GET /api/workspaces/<ws>/git/diff?path=<path>&mode=<mode>[&repo=<repo>]`.
    fn git_diff(
        &self,
        ws: &str,
        path: &str,
        mode: DiffMode,
        repo: Option<&str>,
    ) -> BoxFuture<'static, Fetched>;
}

/// What the shell hands the overlays: their own routes and the Git page's.
#[derive(Clone)]
pub struct OverlaySources {
    pub data: Arc<dyn OverlayData>,
    pub git: Arc<dyn GitData>,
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

/// `encodeURIComponent(s)` (a Rust string has no lone surrogate, so it
/// never throws).
pub fn uri_component(s: &str) -> String {
    claudius_core::js_string::encode_uri_component(s).unwrap_or_default()
}

/// `URLSearchParams`' value serialization
/// (`application/x-www-form-urlencoded`): `A-Z a-z 0-9 * - . _` kept, a
/// space as `+`, every other byte of the UTF-8 as `%XX`.
pub fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Every request the trait sends, as the TS builds it.
pub mod request {
    use super::*;

    /// ContextOverlay's `` `/api/sessions/${sessionId}/context` `` (the id
    /// as is; SkillsOverlay encodes it, and a session id is a UUID either
    /// way).
    pub fn context(session_id: &str) -> Request {
        Request::get(format!(
            "/api/sessions/{}/context",
            encode_uri_component(session_id)
        ))
    }

    pub fn skill_overrides(cwd: &str) -> Request {
        Request::get(format!(
            "/api/settings/skill-overrides?cwd={}",
            encode_uri_component(cwd)
        ))
    }

    /// `JSON.stringify({ cwd, name, value })`.
    pub fn set_skill_override(cwd: &str, name: &str, value: &str) -> Request {
        let mut body = Map::new();
        body.insert("cwd".into(), cwd.into());
        body.insert("name".into(), name.into());
        body.insert("value".into(), value.into());
        Request::new("POST", "/api/settings/skill-overrides")
            .header("Content-Type", "application/json")
            .body(Value::Object(body).to_string())
    }
}

/// `await res.json()`: the body (a leading BOM dropped) parsed.
pub fn res_json(res: &Response) -> Result<Value, String> {
    res.read_json()
}

/// ContextOverlay's read: `HTTP <status>` when not ok, else the JSON.
pub fn read_context(res: &Response) -> Result<Value, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    res_json(res)
}

/// `r.ok ? r.json() : null`.
pub fn read_ok_json(res: &Response) -> Result<Option<Value>, String> {
    if !res.ok() {
        return Ok(None);
    }
    res_json(res).map(Some)
}

/// Skill overrides are written to the project settings file only.
const SKILL_OVERRIDES_FILE: &str = ".claude/settings.json";

/// `toggle`'s reply (SkillsOverlay.tsx:95-123): the saved JSON, or the
/// server's `error`, or `settingsRequestFailedMessage`'s text.
pub fn read_override_save(res: Result<Response, String>) -> Result<Value, String> {
    let unreached = |detail: String| {
        format!("Not saved: couldn't reach Claudius to update {SKILL_OVERRIDES_FILE} ({detail}).")
    };
    let res = res.map_err(unreached)?;
    if res.ok() {
        return res_json(&res).map_err(unreached);
    }
    let said = res_json(&res)
        .ok()
        .and_then(|d| d.get("error")?.as_str().map(str::to_owned))
        .filter(|e| !e.is_empty());
    Err(said.unwrap_or_else(|| {
        format!(
            "Not saved: couldn't update {SKILL_OVERRIDES_FILE} (HTTP {}).",
            res.status
        )
    }))
}

/// A rejected fetch's `err.message` (the page text without `TypeError: `).
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`OverlayData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportOverlayData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportOverlayData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportOverlayData { transport, rt }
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

    fn send_raw(&self, req: Request) -> BoxFuture<'static, Fetched> {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move {
            t.fetch(req)
                .await
                .map(|r| Reply {
                    status: r.status,
                    body: r.text(),
                })
                .map_err(|e| e.page_text().to_owned())
        });
        async move { task.await.map_err(|e| e.to_string())? }.boxed()
    }
}

impl OverlayData for TransportOverlayData {
    fn context(&self, session_id: &str) -> BoxFuture<'static, Result<Value, String>> {
        let res = self.send(request::context(session_id));
        async move { read_context(&res.await?) }.boxed()
    }

    fn skill_overrides(&self, cwd: &str) -> BoxFuture<'static, Result<Option<Value>, String>> {
        let res = self.send(request::skill_overrides(cwd));
        async move { read_ok_json(&res.await?) }.boxed()
    }

    fn set_skill_override(
        &self,
        cwd: &str,
        name: &str,
        value: &str,
    ) -> BoxFuture<'static, Result<Value, String>> {
        let res = self.send(request::set_skill_override(cwd, name, value));
        async move { read_override_save(res.await) }.boxed()
    }

    fn output_styles(&self, session_id: &str) -> BoxFuture<'static, Fetched> {
        self.send_raw(
            OverlayRequest::OutputStyles {
                session_id: session_id.to_owned(),
            }
            .to_request(),
        )
    }

    fn set_output_style(&self, session_id: &str, style: &str) -> BoxFuture<'static, Fetched> {
        self.send_raw(
            OverlayRequest::SetOutputStyle {
                session_id: session_id.to_owned(),
                style: style.to_owned(),
            }
            .to_request(),
        )
    }

    fn worktrees(&self, cwd: &str) -> BoxFuture<'static, Fetched> {
        self.send_raw(
            OverlayRequest::Worktrees {
                cwd: cwd.to_owned(),
            }
            .to_request(),
        )
    }

    fn usage_behaviors(&self, session_id: &str) -> BoxFuture<'static, Fetched> {
        self.send_raw(
            OverlayRequest::UsageBehaviors {
                session_id: session_id.to_owned(),
            }
            .to_request(),
        )
    }

    fn doctor_files(&self) -> BoxFuture<'static, Fetched> {
        self.send_raw(OverlayRequest::DoctorFiles.to_request())
    }

    fn session_models(&self, session_id: &str) -> BoxFuture<'static, Fetched> {
        self.send_raw(
            OverlayRequest::SessionModels {
                session_id: session_id.to_owned(),
            }
            .to_request(),
        )
    }

    fn git_repos(&self, ws: &str) -> BoxFuture<'static, Fetched> {
        self.send_raw(OverlayRequest::GitRepos { ws: ws.to_owned() }.to_request())
    }

    fn git_status(&self, ws: &str, repo: Option<&str>) -> BoxFuture<'static, Fetched> {
        self.send_raw(
            OverlayRequest::GitStatus {
                ws: ws.to_owned(),
                repo: repo.map(str::to_owned),
            }
            .to_request(),
        )
    }

    fn git_diff(
        &self,
        ws: &str,
        path: &str,
        mode: DiffMode,
        repo: Option<&str>,
    ) -> BoxFuture<'static, Fetched> {
        self.send_raw(
            OverlayRequest::GitDiff {
                ws: ws.to_owned(),
                path: path.to_owned(),
                mode,
                repo: repo.map(str::to_owned),
            }
            .to_request(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GF355: `/context` over a reply with half an emoji.
    #[test]
    fn half_an_emoji_in_a_reply_is_read() {
        let res = |status: u16, body: &str| Response {
            status,
            headers: Default::default(),
            body: body.to_owned().into_bytes().into(),
        };
        let v = read_context(&res(200, r#"{"name":"a \ud83d","max":1e400}"#)).unwrap();
        assert_eq!(v["name"], "a \u{fffd}");
        assert!(read_context(&res(200, "{")).is_err());
        assert_eq!(read_context(&res(500, "{}")), Err("HTTP 500".into()));
    }

    #[test]
    fn the_requests_are_the_components_fetches() {
        // OutputStyleOverlay.tsx:30 / :51: the id through
        // `encodeURIComponent`, the PATCH's header and body.
        let get = OverlayRequest::OutputStyles {
            session_id: "a b/c".into(),
        };
        assert_eq!(get.method(), "GET");
        assert_eq!(get.url(), "/api/sessions/a%20b%2Fc/output-style");
        assert!(get.headers().is_empty() && get.body().is_none());
        let set = OverlayRequest::SetOutputStyle {
            session_id: "s1".into(),
            style: "concise".into(),
        };
        assert_eq!(set.method(), "PATCH");
        assert_eq!(set.url(), "/api/sessions/s1/output-style");
        assert_eq!(set.headers(), [("content-type", "application/json")]);
        assert_eq!(set.body().as_deref(), Some(r#"{"outputStyle":"concise"}"#));
        // WorktreesOverlay.tsx:36: `new URLSearchParams({ cwd })`.
        let wt = OverlayRequest::Worktrees {
            cwd: "/Users/me/My Repo+x~é".into(),
        };
        assert_eq!(wt.method(), "GET");
        assert_eq!(
            wt.url(),
            "/api/worktrees?cwd=%2FUsers%2Fme%2FMy+Repo%2Bx%7E%C3%A9"
        );
        assert!(wt.headers().is_empty() && wt.body().is_none());
        // CostOverlay.tsx:395: `encodeURIComponent(sessionId)`.
        let ub = OverlayRequest::UsageBehaviors {
            session_id: "a b/c".into(),
        };
        assert_eq!(ub.method(), "GET");
        assert_eq!(ub.url(), "/api/sessions/a%20b%2Fc/usage-behaviors");
        assert!(ub.headers().is_empty() && ub.body().is_none());
    }

    #[test]
    fn form_encoding_keeps_only_url_search_params_safe_bytes() {
        assert_eq!(form_encode("aZ09*-._"), "aZ09*-._");
        assert_eq!(form_encode(" !'()~"), "+%21%27%28%29%7E");
    }

    #[test]
    fn a_reply_parses_as_res_json_does() {
        let r = Reply {
            status: 404,
            body: "\u{feff}{\"error\":\"x\"}".into(),
        };
        assert!(!r.ok());
        assert_eq!(r.json(), Ok(json!({"error": "x"})));
        let bad = Reply {
            status: 200,
            body: "nope".into(),
        };
        assert!(bad.ok());
        assert!(bad.json().unwrap_err().contains("is not valid JSON"));
        assert!(
            Reply {
                status: 299,
                body: String::new()
            }
            .ok()
        );
        assert!(
            !Reply {
                status: 300,
                body: String::new()
            }
            .ok()
        );
    }
}
