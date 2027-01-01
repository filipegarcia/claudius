//! What the Memory page reads and does, as the [`MemoryData`] trait: one
//! method per hook call the page makes, each answering what the TS reads
//! out of the response.
//!
//! | Method | Request | Answer |
//! |---|---|---|
//! | [`MemoryData::claude_md`] | `GET /api/claudemd?cwd=` and `…&resolved=1` (useClaudeMd.ts:46) | [`ClaudeMdRead`], or `HTTP <status>` / the fetch or `res.json()` error |
//! | [`MemoryData::save_claude_md`] | `PUT /api/claudemd {scope, cwd, content}` (useClaudeMd.ts:85) | [`Reply`]; a rejected fetch is caught (status 0) |
//! | [`MemoryData::list`] | `GET /api/memory/auto?cwd=` (useAutoMemory.ts:21) / `GET /api/memory/rules?scope=[&cwd=]` (useRules.ts:38) | [`Listing`], or the error |
//! | [`MemoryData::read`] | the same with `&file=` | the content; `None` when not ok, or when the read threw (the page stays on "Loading…") |
//! | [`MemoryData::create`] | `POST` `{filename, type, name, description, body}` / `{filename, body}` | [`Reply`] with the reply's `name` |
//! | [`MemoryData::update`] | `PATCH …&filename=` with the changed fields / `{body}` | [`Reply`] |
//! | [`MemoryData::delete`] | `DELETE …&filename=` | [`Reply`] |
//!
//! [`TransportMemoryData`] sends them through a [`Transport`];
//! [`crate::fixture::FixtureMemoryData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_core::js_string;
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Map, Value};

use crate::types::{ClaudeMdRead, Listing, MemoryType, Resolved, RuleScope, Scope, ScopeFile};

/// A file's contents and (for auto-memory, CC 2.1.347) its `modifiedMs` mtime.
#[derive(Clone, Debug, PartialEq)]
pub struct FileRead {
    pub content: String,
    /// Concurrency token from `GET /api/memory/auto?…&file=`; `None` for rules
    /// or older servers that don't include `modifiedMs`.
    pub modified_ms: Option<f64>,
}

/// A write's answer, as the page reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply<T = ()> {
    /// `res.ok` (a create's: the reply's `name`, when a string).
    Ok(T),
    /// `{ ok: false, status: 409, code: "stale", error }` (CC 2.1.347): the
    /// file changed on disk since it was opened.
    Stale(String),
    /// `{ ok: false, status, error }`: `err.error ?? "HTTP <status>"`.
    Failed { status: u16, error: String },
    /// The call threw (an uncaught fetch rejection, `null.error`, a bad
    /// success body): the page's handler stops, nothing is shown.
    Rejected(String),
}

/// Which file list a call is for: the auto-memory folder, or one scope's
/// rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Auto,
    Rules(RuleScope),
}

/// A create's body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewFile {
    /// CreateMemoryForm (page.tsx:460): the name and description trimmed.
    Memory {
        filename: String,
        type_: MemoryType,
        name: String,
        description: String,
        body: String,
    },
    /// CreateRuleForm (page.tsx:896).
    Rule { filename: String, body: String },
}

/// An update's body.
#[derive(Clone, Debug, PartialEq)]
pub enum Patch {
    /// EditMemoryForm's changed fields (page.tsx:635-638), in that order, plus
    /// the mtime token from `read` (CC 2.1.347).
    Memory {
        type_: Option<MemoryType>,
        description: Option<String>,
        body: Option<String>,
        expected_modified_ms: Option<f64>,
    },
    /// EditRuleForm's body (page.tsx:987).
    Rule { body: String },
}

/// The page's requests (see the module docs).
pub trait MemoryData: Send + Sync + 'static {
    fn claude_md(&self, cwd: &str) -> BoxFuture<'static, Result<ClaudeMdRead, String>>;
    fn save_claude_md(&self, scope: Scope, cwd: &str, content: &str) -> BoxFuture<'static, Reply>;
    fn list(&self, kind: Kind, cwd: &str) -> BoxFuture<'static, Result<Listing, String>>;
    fn read(&self, kind: Kind, cwd: &str, name: &str) -> BoxFuture<'static, Option<FileRead>>;
    fn create(
        &self,
        kind: Kind,
        cwd: &str,
        file: &NewFile,
    ) -> BoxFuture<'static, Reply<Option<String>>>;
    fn update(
        &self,
        kind: Kind,
        cwd: &str,
        filename: &str,
        patch: &Patch,
    ) -> BoxFuture<'static, Reply>;
    fn delete(&self, kind: Kind, cwd: &str, filename: &str) -> BoxFuture<'static, Reply>;
}

/// `encodeURIComponent(s)` (a lone surrogate can't reach here from a Rust
/// string).
pub fn encode_uri_component(s: &str) -> String {
    js_string::encode_uri_component(s).unwrap_or_default()
}

/// `URLSearchParams.toString()`: `application/x-www-form-urlencoded`.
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

/// Every request the trait's methods send, for the transport and the tests
/// that pin them.
pub mod request {
    use super::*;

    fn json_body(req: Request, body: Map<String, Value>) -> Request {
        req.header("Content-Type", "application/json")
            .body(js::stringify(&Value::Object(body)))
    }

    /// `` `/api/claudemd?cwd=${encodeURIComponent(cwd)}` `` (useClaudeMd.ts:44).
    pub fn claude_md(cwd: &str) -> Request {
        Request::get(format!("/api/claudemd?cwd={}", encode_uri_component(cwd)))
    }

    /// The same with `&resolved=1` (useClaudeMd.ts:48).
    pub fn claude_md_resolved(cwd: &str) -> Request {
        Request::get(format!(
            "/api/claudemd?cwd={}&resolved=1",
            encode_uri_component(cwd)
        ))
    }

    /// `PUT /api/claudemd`, `JSON.stringify({ scope, cwd, content })`
    /// (useClaudeMd.ts:85).
    pub fn save_claude_md(scope: Scope, cwd: &str, content: &str) -> Request {
        let mut body = Map::new();
        body.insert("scope".into(), scope.as_str().into());
        body.insert("cwd".into(), cwd.into());
        body.insert("content".into(), content.into());
        json_body(Request::new("PUT", "/api/claudemd"), body)
    }

    /// The rules' query: `scope`, then `extra`, then `cwd` for a project
    /// scope with a cwd (useRules.ts:30, :65).
    fn rules_query(scope: RuleScope, extra: Option<(&str, &str)>, cwd: &str) -> String {
        let mut pairs = vec![("scope", scope.as_str())];
        if let Some(p) = extra {
            pairs.push(p);
        }
        if scope == RuleScope::Project && !cwd.is_empty() {
            pairs.push(("cwd", cwd));
        }
        search_params(&pairs)
    }

    fn auto_url(cwd: &str, extra: Option<(&str, &str)>) -> String {
        let mut url = format!("/api/memory/auto?cwd={}", encode_uri_component(cwd));
        if let Some((k, v)) = extra {
            url.push_str(&format!("&{k}={}", encode_uri_component(v)));
        }
        url
    }

    fn rules_url(scope: RuleScope, cwd: &str, extra: Option<(&str, &str)>) -> String {
        format!("/api/memory/rules?{}", rules_query(scope, extra, cwd))
    }

    fn url(kind: Kind, cwd: &str, extra: Option<(&str, &str)>) -> String {
        match kind {
            Kind::Auto => auto_url(cwd, extra),
            Kind::Rules(scope) => rules_url(scope, cwd, extra),
        }
    }

    /// The list (useAutoMemory.ts:21, useRules.ts:38).
    pub fn list(kind: Kind, cwd: &str) -> Request {
        Request::get(url(kind, cwd, None))
    }

    /// One file (useAutoMemory.ts:49, useRules.ts:67).
    pub fn read(kind: Kind, cwd: &str, name: &str) -> Request {
        Request::get(url(kind, cwd, Some(("file", name))))
    }

    /// `POST` (useAutoMemory.ts:69, useRules.ts:85).
    pub fn create(kind: Kind, cwd: &str, file: &NewFile) -> Request {
        let mut body = Map::new();
        match file {
            NewFile::Memory {
                filename,
                type_,
                name,
                description,
                body: text,
            } => {
                body.insert("filename".into(), filename.as_str().into());
                body.insert("type".into(), type_.as_str().into());
                body.insert("name".into(), name.as_str().into());
                body.insert("description".into(), description.as_str().into());
                body.insert("body".into(), text.as_str().into());
            }
            NewFile::Rule {
                filename,
                body: text,
            } => {
                body.insert("filename".into(), filename.as_str().into());
                body.insert("body".into(), text.as_str().into());
            }
        }
        json_body(Request::new("POST", url(kind, cwd, None)), body)
    }

    /// `PATCH …&filename=` (useAutoMemory.ts:91, useRules.ts:107).
    pub fn update(kind: Kind, cwd: &str, filename: &str, patch: &Patch) -> Request {
        let mut body = Map::new();
        match patch {
            Patch::Memory {
                type_,
                description,
                body: text,
                expected_modified_ms,
            } => {
                if let Some(t) = type_ {
                    body.insert("type".into(), t.as_str().into());
                }
                if let Some(d) = description {
                    body.insert("description".into(), d.as_str().into());
                }
                if let Some(b) = text {
                    body.insert("body".into(), b.as_str().into());
                }
                if let Some(ms) = expected_modified_ms
                    && ms.is_finite()
                    && let Some(n) = serde_json::Number::from_f64(*ms)
                {
                    body.insert("expectedModifiedMs".into(), Value::Number(n));
                }
            }
            Patch::Rule { body: text } => {
                body.insert("body".into(), text.as_str().into());
            }
        }
        json_body(
            Request::new("PATCH", url(kind, cwd, Some(("filename", filename)))),
            body,
        )
    }

    /// `DELETE …&filename=` (useAutoMemory.ts:113, useRules.ts:129).
    pub fn delete(kind: Kind, cwd: &str, filename: &str) -> Request {
        Request::new("DELETE", url(kind, cwd, Some(("filename", filename))))
    }
}

/// `await res.json()`: the body (one leading BOM dropped) through
/// `JSON.parse`, or V8's `SyntaxError` message.
pub fn res_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    js::json_parse(text)
}

/// useClaudeMd's read of its two answers (useClaudeMd.ts:51-56): `HTTP
/// <status>` when the first isn't ok; its `scopes`; the second's
/// hierarchy when it is ok.
pub fn read_claude_md(a: &Response, r: &Response) -> Result<ClaudeMdRead, String> {
    if !a.ok() {
        return Err(format!("HTTP {}", a.status));
    }
    let av = res_json(a)?;
    let resolved = if r.ok() {
        Some(Resolved::from_json(&res_json(r)?))
    } else {
        None
    };
    let scopes = av
        .get("scopes")
        .and_then(Value::as_array)
        .map(|s| s.iter().filter_map(ScopeFile::from_json).collect())
        .unwrap_or_default();
    Ok(ClaudeMdRead { scopes, resolved })
}

/// A list's read (useAutoMemory.ts:22-25, useRules.ts:39-42).
pub fn read_list(res: &Response) -> Result<Listing, String> {
    if !res.ok() {
        return Err(format!("HTTP {}", res.status));
    }
    Ok(Listing::from_json(&res_json(res)?))
}

/// `readFile`'s read (useAutoMemory.ts:53-62): `{ content, modifiedMs }`,
/// `None` when not ok or when the body doesn't parse (the TS throws, the page's
/// `then` never runs).
pub fn read_file(res: &Response) -> Option<FileRead> {
    if !res.ok() {
        return None;
    }
    let v = res_json(res).ok()?;
    let content = v.get("content").and_then(Value::as_str)?.to_owned();
    let modified_ms = v
        .get("modifiedMs")
        .and_then(Value::as_f64)
        .filter(|ms| ms.is_finite());
    Some(FileRead {
        content,
        modified_ms,
    })
}

/// `readFile`'s content only (legacy helper for tests).
pub fn read_content(res: &Response) -> Option<String> {
    read_file(res).map(|r| r.content)
}

/// A refused write (useAutoMemory.ts:75-77, :111-119):
/// `(await res.json().catch(() => ({}))).error ?? "HTTP <status>"`; a
/// `null` body throws reading `.error`. `409` with `code: "stale"` maps to
/// [`Reply::Stale`] (CC 2.1.347).
pub fn read_failure<T>(res: &Response) -> Reply<T> {
    let status = res.status;
    let fallback = || format!("HTTP {status}");
    match res_json(res) {
        Ok(Value::Null) => {
            Reply::Rejected("Cannot read properties of null (reading 'error')".into())
        }
        Ok(Value::Object(m)) => {
            let error = match m.get("error") {
                None | Some(Value::Null) => fallback(),
                e => js::to_string(e),
            };
            if status == 409 && m.get("code").and_then(Value::as_str) == Some("stale") {
                Reply::Stale(error)
            } else {
                Reply::Failed { status, error }
            }
        }
        _ => Reply::Failed {
            status,
            error: fallback(),
        },
    }
}

/// An update's or delete's answer.
pub fn read_reply(res: &Response) -> Reply {
    if res.ok() {
        Reply::Ok(())
    } else {
        read_failure(res)
    }
}

/// A create's answer (useAutoMemory.ts:79): ok reads `data.name` (a body
/// that doesn't parse throws).
pub fn read_created(res: &Response) -> Reply<Option<String>> {
    if !res.ok() {
        return read_failure(res);
    }
    match res_json(res) {
        Ok(v) => Reply::Ok(v.get("name").and_then(Value::as_str).map(str::to_owned)),
        Err(e) => Reply::Rejected(e),
    }
}

/// A rejected fetch's `err.message`: the transport's page text without its
/// `TypeError: ` (`String(err)` has it, `err.message` doesn't).
pub fn rejection_message(page_text: &str) -> String {
    page_text
        .strip_prefix("TypeError: ")
        .unwrap_or(page_text)
        .to_owned()
}

/// [`MemoryData`] over a [`Transport`], its futures run on the engine's
/// runtime.
pub struct TransportMemoryData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportMemoryData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportMemoryData { transport, rt }
    }

    /// Sends `req` on the runtime: the response, or the rejection's
    /// message.
    fn send(&self, req: Request) -> BoxFuture<'static, Result<Response, String>> {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move {
            t.fetch(req)
                .await
                .map_err(|e| rejection_message(e.page_text()))
        });
        async move { task.await.map_err(|e| e.to_string())? }.boxed()
    }

    /// Runs `read` there too: a large file's answer would hold the main
    /// thread.
    fn read<T: Send + 'static>(
        &self,
        read: impl Future<Output = T> + Send + 'static,
    ) -> impl Future<Output = Result<T, String>> + Send + 'static {
        let task = self.rt.spawn(read);
        async move { task.await.map_err(|e| e.to_string()) }
    }
}

impl MemoryData for TransportMemoryData {
    fn claude_md(&self, cwd: &str) -> BoxFuture<'static, Result<ClaudeMdRead, String>> {
        // `Promise.all`: both sent at once.
        let a = self.send(request::claude_md(cwd));
        let r = self.send(request::claude_md_resolved(cwd));
        let read = self.read(async move {
            let (a, r) = futures::join!(a, r);
            read_claude_md(&a?, &r?)
        });
        async move { read.await? }.boxed()
    }

    fn save_claude_md(&self, scope: Scope, cwd: &str, content: &str) -> BoxFuture<'static, Reply> {
        let res = self.send(request::save_claude_md(scope, cwd, content));
        async move {
            match res.await {
                Ok(r) => read_reply(&r),
                // `catch (err)`: `{ ok: false, status: 0, error: err.message }`.
                Err(e) => Reply::Failed {
                    status: 0,
                    error: e,
                },
            }
        }
        .boxed()
    }

    fn list(&self, kind: Kind, cwd: &str) -> BoxFuture<'static, Result<Listing, String>> {
        let res = self.send(request::list(kind, cwd));
        let read = self.read(async move { read_list(&res.await?) });
        async move { read.await? }.boxed()
    }

    fn read(&self, kind: Kind, cwd: &str, name: &str) -> BoxFuture<'static, Option<FileRead>> {
        let res = self.send(request::read(kind, cwd, name));
        let read = self.read(async move { read_file(&res.await.ok()?) });
        async move { read.await.ok()? }.boxed()
    }

    fn create(
        &self,
        kind: Kind,
        cwd: &str,
        file: &NewFile,
    ) -> BoxFuture<'static, Reply<Option<String>>> {
        let res = self.send(request::create(kind, cwd, file));
        async move {
            match res.await {
                Ok(r) => read_created(&r),
                Err(e) => Reply::Rejected(e),
            }
        }
        .boxed()
    }

    fn update(
        &self,
        kind: Kind,
        cwd: &str,
        filename: &str,
        patch: &Patch,
    ) -> BoxFuture<'static, Reply> {
        let res = self.send(request::update(kind, cwd, filename, patch));
        async move {
            match res.await {
                Ok(r) => read_reply(&r),
                Err(e) => Reply::Rejected(e),
            }
        }
        .boxed()
    }

    fn delete(&self, kind: Kind, cwd: &str, filename: &str) -> BoxFuture<'static, Reply> {
        let res = self.send(request::delete(kind, cwd, filename));
        async move {
            match res.await {
                Ok(r) => read_reply(&r),
                Err(e) => Reply::Rejected(e),
            }
        }
        .boxed()
    }
}
