//! The Account page's requests, as page.tsx and `useCostOverview` build
//! them, and its reads of the answers (the error texts it shows), over a
//! scripted transport; and the fixture's writes.

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use claudius_transport::{Request, Response, StreamResponse, Transport, TransportError};
use claudius_usage::data::{
    TransportUsageData, UsageData, accounts_state, read_account, read_accounts, read_added,
    read_flow, read_mutation, read_oauth_complete, read_overview, read_profile, read_sessions,
    refusal, request,
};
use claudius_usage::fixture::{Answer, Call, FixtureUsageData};
use claudius_usage::page::Mutation;
use claudius_usage::sign_in::OAuthError;
use claudius_usage::types::{AccountKind, AddAccountInput};
use serde_json::json;

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

const JSON: &str = "application/json";

fn parts(r: &Request) -> (&str, &str, Option<&str>) {
    (
        r.method.as_str(),
        r.url.as_str(),
        r.body.as_deref().map(|b| std::str::from_utf8(b).unwrap()),
    )
}

#[test]
fn the_requests() {
    assert_eq!(parts(&request::accounts()), ("GET", "/api/accounts", None));
    assert_eq!(parts(&request::sessions()), ("GET", "/api/sessions", None));
    assert_eq!(
        request::account("a b/c?").url,
        "/api/account?sessionId=a%20b%2Fc%3F"
    );
    assert_eq!(
        request::profile("acc_1", false).url,
        "/api/accounts/profile?id=acc_1"
    );
    assert_eq!(
        request::profile("a&b", true).url,
        "/api/accounts/profile?id=a%26b&refresh=1"
    );
    assert_eq!(
        parts(&request::overview()),
        ("GET", "/api/cost/overview", None)
    );
    for r in [
        request::accounts(),
        request::sessions(),
        request::overview(),
        request::delete("x"),
    ] {
        assert!(r.headers.is_empty(), "{} sends no headers", r.url);
    }
    assert_eq!(
        parts(&request::switch("acc_2")),
        (
            "PATCH",
            "/api/accounts",
            Some(r#"{"activeProfileId":"acc_2"}"#)
        )
    );
    assert_eq!(
        parts(&request::delete("acc 2")),
        ("DELETE", "/api/accounts?id=acc%202", None)
    );
    assert_eq!(
        parts(&request::set_auto_rotate(true)),
        (
            "PATCH",
            "/api/accounts",
            Some(r#"{"autoRotateOnRateLimit":true}"#)
        )
    );
    let input = AddAccountInput {
        label: "W\u{e9}rk \"2\"".into(),
        kind: AccountKind::ApiKey,
        secret: Some("k".into()),
        bedrock: None,
    };
    assert_eq!(
        parts(&request::add(&input)),
        (
            "POST",
            "/api/accounts",
            Some("{\"label\":\"W\u{e9}rk \\\"2\\\"\",\"kind\":\"api-key\",\"secret\":\"k\"}")
        )
    );
    assert_eq!(
        parts(&request::oauth_start()),
        ("POST", "/api/accounts/oauth", Some(r#"{"action":"start"}"#))
    );
    assert_eq!(
        parts(&request::oauth_complete("f1", "c#s", "Max")),
        (
            "POST",
            "/api/accounts/oauth",
            Some(r#"{"action":"complete","flowId":"f1","code":"c#s","label":"Max"}"#)
        )
    );
    for r in [
        request::switch("a"),
        request::set_auto_rotate(false),
        request::add(&input),
        request::oauth_start(),
        request::oauth_complete("f", "c", "l"),
    ] {
        assert_eq!(
            r.headers,
            vec![("Content-Type".to_owned(), JSON.to_owned())],
            "{} {}",
            r.method,
            r.url
        );
    }
}

const STATE: &str = r#"{"profiles":[{"id":"acc_1","label":"Work","kind":"api-key","secretPreview":"…abcd","createdAt":"2026-12-01T00:00:00.000Z"},{"id":"acc_2","label":"AWS","kind":"bedrock","secretPreview":"","createdAt":1,"bedrock":{"auth":"ambient","region":"us-east-1"}}],"activeProfileId":"acc_1","autoRotateOnRateLimit":true}"#;

#[test]
fn the_accounts_reads() {
    let s = read_accounts(&res(200, STATE)).unwrap().unwrap();
    assert_eq!(s.profiles.len(), 2);
    assert_eq!(s.profiles[0].secret_preview, "\u{2026}abcd");
    assert_eq!(
        s.profiles[1].bedrock.as_ref().unwrap()["region"],
        "us-east-1"
    );
    assert_eq!(s.active_profile_id.as_deref(), Some("acc_1"));
    assert!(s.auto_rotate_on_rate_limit);
    // `null` is no state; a sparse one defaults.
    assert_eq!(read_accounts(&res(200, "null")).unwrap(), None);
    let sparse = accounts_state(&json!({"activeProfileId": 7, "autoRotateOnRateLimit": 1}));
    assert!(sparse.profiles.is_empty());
    assert_eq!(sparse.active_profile_id.as_deref(), Some("7"));
    assert!(sparse.auto_rotate_on_rate_limit);
    let none = accounts_state(&json!({"activeProfileId": null, "autoRotateOnRateLimit": ""}));
    assert_eq!(none.active_profile_id, None);
    assert!(!none.auto_rotate_on_rate_limit);
    // A refusal: the body's error, else the status.
    assert_eq!(
        read_accounts(&res(500, r#"{"error":"disk full"}"#)).unwrap_err(),
        "disk full"
    );
    assert_eq!(read_accounts(&res(500, "oops")).unwrap_err(), "HTTP 500");
    assert_eq!(read_accounts(&res(503, "{}")).unwrap_err(), "HTTP 503");
    assert_eq!(
        read_accounts(&res(500, r#"{"error":{"code":1}}"#)).unwrap_err(),
        "[object Object]"
    );
    // A `null` body: reading `.error` throws.
    assert_eq!(
        refusal(&res(500, "null")).unwrap_err(),
        "Cannot read properties of null (reading 'error')"
    );
    assert_eq!(
        read_accounts(&res(500, "null")).unwrap_err(),
        "Cannot read properties of null (reading 'error')"
    );
    // An ok body that isn't JSON: `JSON.parse`'s message.
    assert_eq!(
        read_accounts(&res(200, "")).unwrap_err(),
        "Unexpected end of JSON input"
    );
}

#[test]
fn the_session_reads() {
    let first = read_sessions(&res(200, r#"[{"id":"s1"},{"id":"s2"}]"#)).unwrap();
    assert_eq!(first.unwrap()["id"], "s1");
    assert_eq!(read_sessions(&res(200, "[]")).unwrap(), None);
    assert_eq!(read_sessions(&res(200, r#"{"id":"s1"}"#)).unwrap(), None);
    assert_eq!(read_sessions(&res(200, "[0]")).unwrap(), None);
    // No status check: an error body that's an array still reads.
    assert!(
        read_sessions(&res(500, r#"[{"id":"x"}]"#))
            .unwrap()
            .is_some()
    );
    assert!(read_sessions(&res(200, "<html>")).is_err());
    // The session's account.
    let a = read_account(&res(
        200,
        r#"{"email":"a@b","organization":"Org","subscriptionType":"max","tokenSource":"claude.ai","apiKeySource":null,"apiProvider":"firstParty","fromActiveProfile":{"label":"x"}}"#,
    ))
    .unwrap();
    assert_eq!(a.email.as_deref(), Some("a@b"));
    assert_eq!(a.subscription_type.as_deref(), Some("max"));
    assert_eq!(a.api_key_source, None);
    assert_eq!(a.from_active_profile, None);
    assert_eq!(
        read_account(&res(404, r#"{"error":"session not found"}"#)).unwrap_err(),
        "session not found"
    );
}

#[test]
fn the_profile_reads() {
    let info = read_profile(&res(
        200,
        r#"{"info":{"provider":"bedrock","profileId":"acc_2","profileLabel":"AWS","profileKind":"bedrock","bedrockSummary":"us-east-1","errored":false}}"#,
    ))
    .unwrap()
    .unwrap();
    assert_eq!(info.provider.as_deref(), Some("bedrock"));
    assert_eq!(info.profile_label, "AWS");
    assert_eq!(info.bedrock_summary.as_deref(), Some("us-east-1"));
    assert!(!info.errored);
    let errored = read_profile(&res(
        200,
        r#"{"info":{"profileLabel":"Max","profileKind":"oauth-token","errored":true,"error":"401"}}"#,
    ))
    .unwrap()
    .unwrap();
    assert!(errored.errored);
    assert_eq!(errored.error.as_deref(), Some("401"));
    // A non-ok answer, no info, a falsy one: nothing.
    assert_eq!(read_profile(&res(404, r#"{"error":"x"}"#)).unwrap(), None);
    assert_eq!(read_profile(&res(200, "{}")).unwrap(), None);
    assert_eq!(read_profile(&res(200, r#"{"info":null}"#)).unwrap(), None);
    assert_eq!(read_profile(&res(200, r#"{"info":0}"#)).unwrap(), None);
    // Destructuring a `null` body throws; a bad body is `JSON.parse`'s.
    assert_eq!(
        read_profile(&res(200, "null")).unwrap_err(),
        "Cannot destructure property 'info' of '(intermediate value)' as it is null."
    );
    assert_eq!(
        read_profile(&res(200, "")).unwrap_err(),
        "Unexpected end of JSON input"
    );
}

#[test]
fn the_overview_read() {
    let d = read_overview(&res(
        200,
        r#"{"days":[{"date":"2026-12-05","usd":3,"byProject":{"pb":1,"pa":2},"byAccount":{"_unpinned":3}}],"projects":[{"key":"pa","label":"A","usd":2,"sessions":1,"workspaceId":"w"}],"accounts":[{"key":"_unpinned","label":"No profile","usd":3,"sessions":1}],"totalUsd":3,"todayUsd":0,"weekUsd":3,"monthUsd":3}"#,
    ))
    .unwrap();
    assert_eq!(d.days.len(), 1);
    // The splits keep the server's key order (a JS object's).
    assert_eq!(
        d.days[0].by_project,
        vec![("pb".to_owned(), 1.0), ("pa".to_owned(), 2.0)]
    );
    assert_eq!(d.days[0].by_account, vec![("_unpinned".to_owned(), 3.0)]);
    assert_eq!(d.projects[0].label, "A");
    assert_eq!(d.accounts[0].key, "_unpinned");
    assert_eq!(
        (d.total_usd, d.today_usd, d.week_usd, d.month_usd),
        (3.0, 0.0, 3.0, 3.0)
    );
    // useCostOverview: the body's error, else the status.
    assert_eq!(read_overview(&res(500, "")).unwrap_err(), "HTTP 500");
    assert_eq!(
        read_overview(&res(500, r#"{"error":"db locked"}"#)).unwrap_err(),
        "db locked"
    );
}

#[test]
fn the_mutation_reads() {
    match read_mutation(&res(200, STATE)) {
        Mutation::State(Some(s)) => assert_eq!(s.profiles.len(), 2),
        other => panic!("{other:?}"),
    }
    assert_eq!(read_mutation(&res(200, "null")), Mutation::State(None));
    assert_eq!(
        read_mutation(&res(404, r#"{"error":"profile not found"}"#)),
        Mutation::Refused("profile not found".into())
    );
    assert_eq!(
        read_mutation(&res(400, "")),
        Mutation::Refused("HTTP 400".into())
    );
    // A throw inside the handler: an unhandled rejection, nothing changes.
    assert_eq!(read_mutation(&res(400, "null")), Mutation::Rejected);
    assert_eq!(read_mutation(&res(200, "nope")), Mutation::Rejected);
}

#[test]
fn the_add_and_oauth_reads() {
    let s = read_added(&res(200, &format!(r#"{{"profile":{{}},"state":{STATE}}}"#)))
        .unwrap()
        .unwrap();
    assert_eq!(s.active_profile_id.as_deref(), Some("acc_1"));
    assert_eq!(read_added(&res(200, "{}")).unwrap(), None);
    assert_eq!(
        read_added(&res(200, "null")).unwrap_err(),
        "Cannot read properties of null (reading 'state')"
    );
    assert_eq!(
        read_added(&res(400, r#"{"error":"label is required"}"#)).unwrap_err(),
        "label is required"
    );
    assert_eq!(
        read_added(&res(502, "bad gateway")).unwrap_err(),
        "HTTP 502"
    );
    let f = read_flow(&res(
        200,
        r#"{"flowId":"f1","authUrl":"https://claude.ai/oauth/authorize?code=true"}"#,
    ))
    .unwrap();
    assert_eq!(f.flow_id, "f1");
    assert_eq!(f.auth_url, "https://claude.ai/oauth/authorize?code=true");
    assert_eq!(
        read_flow(&res(200, "null")).unwrap_err(),
        "Cannot read properties of null (reading 'authUrl')"
    );
    assert_eq!(
        read_flow(&res(500, r#"{"error":"keychain locked"}"#)).unwrap_err(),
        "keychain locked"
    );
}

/// Answers each request with the next scripted response (or a rejection),
/// logging what was sent.
struct Scripted {
    answers: Mutex<Vec<Result<(u16, String), TransportError>>>,
    sent: Mutex<Vec<Request>>,
}

#[async_trait::async_trait]
impl Transport for Scripted {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        self.sent.lock().unwrap().push(req);
        let (status, body) = self.answers.lock().unwrap().remove(0)?;
        Ok(StreamResponse {
            status,
            headers: http::HeaderMap::new(),
            body: Box::pin(futures::stream::once(async move { Ok(Bytes::from(body)) })),
        })
    }

    fn shared(&self) -> Arc<dyn Transport> {
        unreachable!("no event source here")
    }
}

#[test]
fn over_a_transport() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t = Arc::new(Scripted {
        answers: Mutex::new(vec![
            Ok((200, STATE.into())),
            Err(TransportError::Network("refused".into())),
            Ok((200, r#"[{"id":"s1"}]"#.into())),
            Ok((200, r#"{"apiProvider":"vertex"}"#.into())),
            Ok((
                200,
                r#"{"info":{"profileLabel":"Work","profileKind":"api-key"}}"#.into(),
            )),
            Ok((200, r#"{"totalUsd":4}"#.into())),
            Ok((404, r#"{"error":"profile not found"}"#.into())),
            Err(TransportError::Network("refused".into())),
            Ok((200, "null".into())),
            Ok((400, r#"{"error":"secret is required"}"#.into())),
            Ok((200, r#"{"flowId":"f","authUrl":"https://x"}"#.into())),
            Ok((400, r#"{"error":"OAuth flow expired or unknown"}"#.into())),
        ]),
        sent: Mutex::new(Vec::new()),
    });
    let data = TransportUsageData::new(t.clone(), rt.handle().clone());
    assert_eq!(
        rt.block_on(data.accounts())
            .unwrap()
            .unwrap()
            .profiles
            .len(),
        2
    );
    assert_eq!(rt.block_on(data.accounts()).unwrap_err(), "Failed to fetch");
    assert_eq!(rt.block_on(data.sessions()).unwrap().unwrap()["id"], "s1");
    assert_eq!(
        rt.block_on(data.account("s1"))
            .unwrap()
            .api_provider
            .as_deref(),
        Some("vertex")
    );
    assert_eq!(
        rt.block_on(data.profile("acc_1", true))
            .unwrap()
            .unwrap()
            .profile_label,
        "Work"
    );
    assert_eq!(rt.block_on(data.overview()).unwrap().total_usd, 4.0);
    assert_eq!(
        rt.block_on(data.switch("nope")),
        Mutation::Refused("profile not found".into())
    );
    // A rejected mutation changes nothing.
    assert_eq!(rt.block_on(data.delete("acc_1")), Mutation::Rejected);
    assert_eq!(
        rt.block_on(data.set_auto_rotate(false)),
        Mutation::State(None)
    );
    let input = AddAccountInput {
        label: "K".into(),
        kind: AccountKind::ApiKey,
        secret: Some(String::new()),
        bedrock: None,
    };
    assert_eq!(
        rt.block_on(data.add(&input)).unwrap_err(),
        "secret is required"
    );
    assert_eq!(
        rt.block_on(data.oauth_start()).unwrap().auth_url,
        "https://x"
    );
    assert_eq!(
        rt.block_on(data.oauth_complete("f", "c", "K")).unwrap_err(),
        OAuthError::new("OAuth flow expired or unknown")
    );
    let sent: Vec<(String, String)> = t
        .sent
        .lock()
        .unwrap()
        .iter()
        .map(|r| (r.method.clone(), r.url.clone()))
        .collect();
    let want = [
        ("GET", "/api/accounts"),
        ("GET", "/api/accounts"),
        ("GET", "/api/sessions"),
        ("GET", "/api/account?sessionId=s1"),
        ("GET", "/api/accounts/profile?id=acc_1&refresh=1"),
        ("GET", "/api/cost/overview"),
        ("PATCH", "/api/accounts"),
        ("DELETE", "/api/accounts?id=acc_1"),
        ("PATCH", "/api/accounts"),
        ("POST", "/api/accounts"),
        ("POST", "/api/accounts/oauth"),
        ("POST", "/api/accounts/oauth"),
    ];
    assert_eq!(
        sent,
        want.iter()
            .map(|(m, u)| ((*m).to_owned(), (*u).to_owned()))
            .collect::<Vec<_>>()
    );
}

const APPEAL: &str = "https://claude.ai/restricted?ref=TS-0a1b2c3d-1111-2222-3333-444455556666";
const NOTICE: &str = "Your account is on hold and can't sign in to Claude Code. View details or appeal: https://claude.ai/restricted?ref=TS-0a1b2c3d-1111-2222-3333-444455556666 (Reference: TS-0a1b2c3d-1111-2222-3333-444455556666)";

/// CC 2.1.330: `onOAuthComplete` throws the refusal's `error` with its
/// `appealUrl` (page.tsx:420-424), which the catch keeps when it's a string
/// (:776-777); every other failure has none.
#[test]
fn cc_2_1_330_a_refused_complete_carries_its_appeal_url() {
    let on_hold = serde_json::to_string(&json!({"error": NOTICE, "appealUrl": APPEAL})).unwrap();
    assert_eq!(
        read_oauth_complete(&res(400, &on_hold)),
        Err(OAuthError::with_appeal(NOTICE, APPEAL))
    );
    for (status, body, message, appeal) in [
        // Not a string: `typeof appealUrl === "string" ? appealUrl : null`.
        (400, r#"{"error":"nope","appealUrl":7}"#, "nope", None),
        (400, r#"{"error":"nope","appealUrl":null}"#, "nope", None),
        // Kept beside the fallback text (SignInErrorText links it only
        // where the text holds it).
        (
            400,
            r#"{"appealUrl":"https://claude.ai/restricted"}"#,
            "HTTP 400",
            Some("https://claude.ai/restricted"),
        ),
        // `r.json().catch(() => ({}))`.
        (502, "<html>", "HTTP 502", None),
        // `e.error` throws on `null` before `e.appealUrl` is read.
        (
            400,
            "null",
            "Cannot read properties of null (reading 'error')",
            None,
        ),
        // An ok answer the page can't read.
        (
            200,
            "null",
            "Cannot read properties of null (reading 'state')",
            None,
        ),
    ] {
        let want = OAuthError {
            message: message.to_owned(),
            appeal_url: appeal.map(str::to_owned),
        };
        assert_eq!(read_oauth_complete(&res(status, body)), Err(want), "{body}");
    }
    // The route's ok answer: `{state, emailAddress}`.
    let ok = format!(r#"{{"state":{STATE},"emailAddress":"a@b.c"}}"#);
    assert_eq!(
        read_oauth_complete(&res(200, &ok))
            .unwrap()
            .unwrap()
            .profiles
            .len(),
        2
    );
    assert_eq!(
        read_oauth_complete(&res(200, r#"{"state":null}"#)),
        Ok(None)
    );

    // Over the transport: the route's answer, then a rejected fetch.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t = Arc::new(Scripted {
        answers: Mutex::new(vec![
            Ok((400, on_hold)),
            Err(TransportError::Network("refused".into())),
        ]),
        sent: Mutex::new(Vec::new()),
    });
    let data = TransportUsageData::new(t.clone(), rt.handle().clone());
    assert_eq!(
        rt.block_on(data.oauth_complete("flow-330", "code#x", "Work")),
        Err(OAuthError::with_appeal(NOTICE, APPEAL))
    );
    assert_eq!(
        rt.block_on(data.oauth_complete("flow-330", "code#x", "Work")),
        Err(OAuthError::new("Failed to fetch"))
    );
    assert_eq!(t.sent.lock().unwrap()[0].url, "/api/accounts/oauth");

    // The fixture answers an override in place of its rule.
    let f = FixtureUsageData::demo();
    f.set_oauth_complete(Some(Answer::Ready(Err(OAuthError::with_appeal(
        NOTICE, APPEAL,
    )))));
    assert_eq!(
        rt.block_on(f.oauth_complete("flow-330", "good-code#state", "Work")),
        Err(OAuthError::with_appeal(NOTICE, APPEAL))
    );
}

#[test]
fn the_fixture_writes() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let f = FixtureUsageData::demo();
    let before = rt.block_on(f.accounts()).unwrap().unwrap();
    assert!(before.profiles.len() >= 2);
    let second = before.profiles[1].id.clone();
    // Switch, toggle, add, delete: each answers the new state.
    let Mutation::State(Some(s)) = rt.block_on(f.switch(&second)) else {
        panic!("switch")
    };
    assert_eq!(s.active_profile_id.as_deref(), Some(second.as_str()));
    let Mutation::State(Some(s)) = rt.block_on(f.set_auto_rotate(true)) else {
        panic!("auto-rotate")
    };
    assert!(s.auto_rotate_on_rate_limit);
    assert_eq!(
        rt.block_on(f.switch("nope")),
        Mutation::Refused("profile not found".into())
    );
    let input = AddAccountInput {
        label: "Fake".into(),
        kind: AccountKind::ApiKey,
        secret: Some("fake-key-0000".into()),
        bedrock: None,
    };
    let s = rt.block_on(f.add(&input)).unwrap().unwrap();
    assert_eq!(s.profiles.len(), before.profiles.len() + 1);
    let added = s.profiles.last().unwrap().clone();
    assert_eq!(
        (added.label.as_str(), added.kind.as_str()),
        ("Fake", "api-key")
    );
    assert_eq!(added.secret_preview, "\u{2026}0000");
    let Mutation::State(Some(s)) = rt.block_on(f.delete(&added.id)) else {
        panic!("delete")
    };
    assert_eq!(s.profiles.len(), before.profiles.len());
    // The OAuth flow never leaves the fixture; a bad code spends it.
    let flow = rt.block_on(f.oauth_start()).unwrap();
    assert!(flow.auth_url.starts_with("https://"));
    assert!(
        rt.block_on(f.oauth_complete(&flow.flow_id, "expired#state", "Max"))
            .is_err()
    );
    let calls = f.calls();
    assert!(calls.contains(&Call::Switch(second.clone())));
    assert!(calls.contains(&Call::AutoRotate(true)));
    assert!(calls.contains(&Call::Add(input)));
    assert!(calls.contains(&Call::OAuthStart));
}
