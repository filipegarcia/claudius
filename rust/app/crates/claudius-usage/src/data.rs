//! What the Account page reads and does, as the [`UsageData`] trait: one
//! method per `fetch` the page and SpendOverview make, each answering what
//! the TS reads out of the response, or the error text it shows.
//!
//! | Method | Request | TS |
//! |---|---|---|
//! | [`UsageData::accounts`] | `GET /api/accounts` | page.tsx:185 |
//! | [`UsageData::sessions`] | `GET /api/sessions` | page.tsx:279 |
//! | [`UsageData::account`] | `GET /api/account?sessionId=` | page.tsx:286 |
//! | [`UsageData::profile`] | `GET /api/accounts/profile?id=[&refresh=1]` | page.tsx:225 |
//! | [`UsageData::overview`] | `GET /api/cost/overview` | `useCostOverview` |
//! | [`UsageData::switch`] | `PATCH /api/accounts` `{activeProfileId}` | `onSwitch` |
//! | [`UsageData::delete`] | `DELETE /api/accounts?id=` | `onDelete` |
//! | [`UsageData::set_auto_rotate`] | `PATCH /api/accounts` `{autoRotateOnRateLimit}` | `onSetAutoRotate` |
//! | [`UsageData::add`] | `POST /api/accounts` `{label, kind, secret?, bedrock?}` | `onAdd` |
//! | [`UsageData::oauth_start`] | `POST /api/accounts/oauth` `{action: "start"}` | `onOAuthStart` |
//! | [`UsageData::oauth_complete`] | `POST /api/accounts/oauth` `{action: "complete", flowId, code, label}` | `onOAuthComplete` |
//!
//! The error texts are what the page shows: the body's `error` (else
//! `HTTP <status>`) for a non-ok answer, the rejected fetch's `err.message`,
//! or `JSON.parse`'s message for a body that isn't JSON. A refused
//! `oauth_complete` also carries the body's `appealUrl` (CC 2.1.330, an
//! [`OAuthError`]).
//! [`TransportUsageData`] sends them through a [`Transport`];
//! [`crate::fixture::FixtureUsageData`] answers from memory.

use std::sync::Arc;

use claudius_agent::js;
use claudius_cost::data::{parse_json, rejection_message};
use claudius_transport::{Request, Response, Transport};
use futures::future::{BoxFuture, FutureExt as _};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::page::Mutation;
use crate::sign_in::OAuthError;
use crate::types::{
    AccountInfo, AccountsState, AddAccountInput, CostOverview, OAuthFlow, ProfileInfo,
};

/// An answer: the value, or the error text the page shows.
pub type UsageFuture<T> = BoxFuture<'static, Result<T, String>>;

/// The Account page's requests (see the module docs).
pub trait UsageData: Send + Sync + 'static {
    /// The mount's accounts fetch: the state (`null` is none), or
    /// `accountsError`.
    fn accounts(&self) -> UsageFuture<Option<AccountsState>>;
    /// The session effect's list: its first entry when truthy.
    fn sessions(&self) -> UsageFuture<Option<Value>>;
    /// The first session's `accountInfo()`, or `accountError`.
    fn account(&self, session_id: &str) -> UsageFuture<AccountInfo>;
    /// The active profile's `info` (none for a non-ok answer or no info).
    fn profile(&self, id: &str, refresh: bool) -> UsageFuture<Option<ProfileInfo>>;
    /// `useCostOverview`'s fetch, or its `error`.
    fn overview(&self) -> UsageFuture<CostOverview>;
    /// `onSwitch`.
    fn switch(&self, id: &str) -> BoxFuture<'static, Mutation>;
    /// `onDelete`.
    fn delete(&self, id: &str) -> BoxFuture<'static, Mutation>;
    /// `onSetAutoRotate`.
    fn set_auto_rotate(&self, on: bool) -> BoxFuture<'static, Mutation>;
    /// `onAdd`: `next.state`, or the error the form shows.
    fn add(&self, input: &AddAccountInput) -> UsageFuture<Option<AccountsState>>;
    /// `onOAuthStart`: the flow, or the error the form shows.
    fn oauth_start(&self) -> UsageFuture<OAuthFlow>;
    /// `onOAuthComplete`: `next.state`, or the error the form shows (with
    /// the on-hold notice's `appealUrl`, CC 2.1.330).
    fn oauth_complete(&self, flow_id: &str, code: &str, label: &str) -> OAuthFuture;
}

/// `onOAuthComplete`'s answer: `next.state`, or the refusal.
pub type OAuthFuture = BoxFuture<'static, Result<Option<AccountsState>, OAuthError>>;

// ---- the requests, as the TS builds them ----------------------------------

fn enc(s: &str) -> String {
    claudius_core::js_string::encode_uri_component(s).unwrap_or_default()
}

fn json_body(method: &str, url: &str, body: &Value) -> Request {
    Request::new(method, url)
        .header("Content-Type", "application/json")
        .body(js::stringify(body))
}

fn object(pairs: &[(&str, Value)]) -> Value {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert((*k).to_owned(), v.clone());
    }
    Value::Object(m)
}

/// Every request the trait's methods send.
pub mod request {
    use super::*;

    pub const ACCOUNTS: &str = "/api/accounts";
    pub const OAUTH: &str = "/api/accounts/oauth";

    pub fn accounts() -> Request {
        Request::get(ACCOUNTS)
    }
    pub fn sessions() -> Request {
        Request::get("/api/sessions")
    }
    pub fn account(session_id: &str) -> Request {
        Request::get(format!("/api/account?sessionId={}", enc(session_id)))
    }
    pub fn profile(id: &str, refresh: bool) -> Request {
        Request::get(format!(
            "/api/accounts/profile?id={}{}",
            enc(id),
            if refresh { "&refresh=1" } else { "" }
        ))
    }
    pub fn overview() -> Request {
        Request::get("/api/cost/overview")
    }
    pub fn switch(id: &str) -> Request {
        json_body(
            "PATCH",
            ACCOUNTS,
            &object(&[("activeProfileId", id.into())]),
        )
    }
    pub fn delete(id: &str) -> Request {
        Request::new("DELETE", format!("{ACCOUNTS}?id={}", enc(id)))
    }
    pub fn set_auto_rotate(on: bool) -> Request {
        json_body(
            "PATCH",
            ACCOUNTS,
            &object(&[("autoRotateOnRateLimit", on.into())]),
        )
    }
    pub fn add(input: &AddAccountInput) -> Request {
        Request::post(ACCOUNTS)
            .header("Content-Type", "application/json")
            .body(input.to_json())
    }
    pub fn oauth_start() -> Request {
        json_body("POST", OAUTH, &object(&[("action", "start".into())]))
    }
    pub fn oauth_complete(flow_id: &str, code: &str, label: &str) -> Request {
        json_body(
            "POST",
            OAUTH,
            &object(&[
                ("action", "complete".into()),
                ("flowId", flow_id.into()),
                ("code", code.into()),
                ("label", label.into()),
            ]),
        )
    }
}

// ---- reading the answers, as the TS does ----------------------------------

/// `value.<key>` as JS reads it: `Err` (the TypeError's message) on
/// `null`, none on a missing key or a non-object.
fn member<'a>(v: &'a Value, key: &str) -> Result<Option<&'a Value>, String> {
    match v {
        Value::Null => Err(format!("Cannot read properties of null (reading '{key}')")),
        Value::Object(m) => Ok(m.get(key).filter(|v| !v.is_null())),
        _ => Ok(None),
    }
}

/// A non-ok answer's text: `(await r.json().catch(() => ({}))).error ??
/// \`HTTP ${r.status}\``; `Err` when the body is `null` (reading `.error`
/// throws).
pub fn refusal(res: &Response) -> Result<String, String> {
    let body = parse_json(res).unwrap_or_else(|_| Value::Object(Map::new()));
    Ok(match member(&body, "error")? {
        Some(e) => js::to_string(Some(e)),
        None => format!("HTTP {}", res.status),
    })
}

fn refused(res: &Response) -> String {
    refusal(res).unwrap_or_else(|e| e)
}

/// `T` from a JSON value, every field defaulting (a value that isn't an
/// object reads as the defaults, as `x?.field` does).
fn lenient<T: DeserializeOwned + Default>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

/// An `AccountsState` as the page reads one (`accounts?.profiles ?? []`
/// and the rest).
pub fn accounts_state(v: &Value) -> AccountsState {
    let profiles = v
        .get("profiles")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(lenient).collect())
        .unwrap_or_default();
    AccountsState {
        profiles,
        active_profile_id: match v.get("activeProfileId") {
            None | Some(Value::Null) => None,
            Some(x) => Some(js::to_string(Some(x))),
        },
        auto_rotate_on_rate_limit: v.get("autoRotateOnRateLimit").is_some_and(js::truthy),
    }
}

fn state_or_none(v: &Value) -> Option<AccountsState> {
    (!v.is_null()).then(|| accounts_state(v))
}

/// The mount's read of `GET /api/accounts`.
pub fn read_accounts(res: &Response) -> Result<Option<AccountsState>, String> {
    if !res.ok() {
        return Err(refused(res));
    }
    Ok(state_or_none(&parse_json(res)?))
}

/// The session effect's read: `Array.isArray(list) ? list[0] ?? null :
/// null`, kept when truthy (no status check, as the TS).
pub fn read_sessions(res: &Response) -> Result<Option<Value>, String> {
    let list = parse_json(res)?;
    Ok(list
        .as_array()
        .and_then(|a| a.first())
        .filter(|v| js::truthy(v))
        .cloned())
}

/// The read of `GET /api/account?sessionId=`.
pub fn read_account(res: &Response) -> Result<AccountInfo, String> {
    if !res.ok() {
        return Err(refused(res));
    }
    Ok(lenient(&parse_json(res)?))
}

/// The profile effect's read: nothing for a non-ok answer or a falsy
/// `info`.
pub fn read_profile(res: &Response) -> Result<Option<ProfileInfo>, String> {
    if !res.ok() {
        return Ok(None);
    }
    let body = parse_json(res)?;
    if body.is_null() {
        return Err(
            "Cannot destructure property 'info' of '(intermediate value)' as it is null.".into(),
        );
    }
    Ok(body
        .get("info")
        .filter(|i| js::truthy(i))
        .map(lenient::<ProfileInfo>))
}

/// `useCostOverview`'s read.
pub fn read_overview(res: &Response) -> Result<CostOverview, String> {
    if !res.ok() {
        return Err(refused(res));
    }
    Ok(lenient(&parse_json(res)?))
}

/// `onSwitch` / `onDelete` / `onSetAutoRotate`'s read.
pub fn read_mutation(res: &Response) -> Mutation {
    if !res.ok() {
        return match refusal(res) {
            Ok(e) => Mutation::Refused(e),
            Err(_) => Mutation::Rejected,
        };
    }
    match parse_json(res) {
        Ok(v) => Mutation::State(state_or_none(&v)),
        Err(_) => Mutation::Rejected,
    }
}

/// `onAdd` / `onOAuthComplete`'s read: `next.state`.
pub fn read_added(res: &Response) -> Result<Option<AccountsState>, String> {
    if !res.ok() {
        return Err(refused(res));
    }
    let next = parse_json(res)?;
    Ok(member(&next, "state")?.and_then(state_or_none))
}

/// `onOAuthComplete`'s read (page.tsx:414-427): [`read_added`]'s, and a
/// refusal's `appealUrl` beside its text (CC 2.1.330: `throw
/// Object.assign(new Error(e.error ?? \`HTTP ${r.status}\`), { appealUrl:
/// e.appealUrl })`), kept when it's a string (`typeof appealUrl === "string"
/// ? appealUrl : null`, page.tsx:776-777).
pub fn read_oauth_complete(res: &Response) -> Result<Option<AccountsState>, OAuthError> {
    if res.ok() {
        return read_added(res).map_err(OAuthError::new);
    }
    let message = refused(res);
    let appeal_url = parse_json(res).ok().and_then(|e| {
        e.get("appealUrl")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    Err(OAuthError {
        message,
        appeal_url,
    })
}

/// `onOAuthStart`'s read (then `window.open(f.authUrl)`, which throws on a
/// `null` body).
pub fn read_flow(res: &Response) -> Result<OAuthFlow, String> {
    if !res.ok() {
        return Err(refused(res));
    }
    let f = parse_json(res)?;
    member(&f, "authUrl")?;
    Ok(lenient(&f))
}

// ---- over a transport -----------------------------------------------------

/// [`UsageData`] through a [`Transport`]: the requests the TS sends,
/// answered by the engine's ported routes. The futures run on `rt` (the
/// engine's runtime); the caller may poll them anywhere.
pub struct TransportUsageData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportUsageData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportUsageData { transport, rt }
    }

    /// Sends `req` on the runtime, then reads the answer with `read`; a
    /// rejection is its `err.message`.
    fn send<T: Send + 'static>(
        &self,
        req: Request,
        read: impl FnOnce(&Response) -> Result<T, String> + Send + 'static,
    ) -> UsageFuture<T> {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move { t.fetch(req).await });
        async move {
            let res = task
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| rejection_message(&e))?;
            read(&res)
        }
        .boxed()
    }

    fn mutate(&self, req: Request) -> BoxFuture<'static, Mutation> {
        let fut = self.send(req, |r| Ok(read_mutation(r)));
        async move { fut.await.unwrap_or(Mutation::Rejected) }.boxed()
    }
}

impl UsageData for TransportUsageData {
    fn accounts(&self) -> UsageFuture<Option<AccountsState>> {
        self.send(request::accounts(), read_accounts)
    }

    fn sessions(&self) -> UsageFuture<Option<Value>> {
        self.send(request::sessions(), read_sessions)
    }

    fn account(&self, session_id: &str) -> UsageFuture<AccountInfo> {
        self.send(request::account(session_id), read_account)
    }

    fn profile(&self, id: &str, refresh: bool) -> UsageFuture<Option<ProfileInfo>> {
        self.send(request::profile(id, refresh), read_profile)
    }

    fn overview(&self) -> UsageFuture<CostOverview> {
        self.send(request::overview(), read_overview)
    }

    fn switch(&self, id: &str) -> BoxFuture<'static, Mutation> {
        self.mutate(request::switch(id))
    }

    fn delete(&self, id: &str) -> BoxFuture<'static, Mutation> {
        self.mutate(request::delete(id))
    }

    fn set_auto_rotate(&self, on: bool) -> BoxFuture<'static, Mutation> {
        self.mutate(request::set_auto_rotate(on))
    }

    fn add(&self, input: &AddAccountInput) -> UsageFuture<Option<AccountsState>> {
        self.send(request::add(input), read_added)
    }

    fn oauth_start(&self) -> UsageFuture<OAuthFlow> {
        self.send(request::oauth_start(), read_flow)
    }

    fn oauth_complete(&self, flow_id: &str, code: &str, label: &str) -> OAuthFuture {
        let fut = self.send(request::oauth_complete(flow_id, code, label), |r| {
            Ok(read_oauth_complete(r))
        });
        // A rejected fetch is its `err.message`, with no `appealUrl`.
        async move { fut.await.map_err(OAuthError::new)? }.boxed()
    }
}
