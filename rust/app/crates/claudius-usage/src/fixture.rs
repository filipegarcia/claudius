//! [`FixtureUsageData`]: the Account page's requests answered from memory,
//! for the app over its fixture, the tests and the screenshots. The
//! account switcher's writes change the fixture's state (as the store
//! would); each answer can be overridden (a value, an error, or never
//! answering, for the loading states), and every call is logged. The
//! browser sign-in never leaves the fixture: its URL is a placeholder and
//! its exchange is a local rule.

use std::sync::{Arc, Mutex};

use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

use crate::data::{OAuthFuture, UsageData, UsageFuture};
use crate::format::day_key;
use crate::page::Mutation;
use crate::sign_in::OAuthError;
use crate::types::{
    AccountInfo, AccountKind, AccountsState, AddAccountInput, CostOverview, OAuthFlow,
    OverviewAccount, OverviewDay, OverviewProject, ProfileInfo, PublicProfile,
    UNPINNED_ACCOUNT_KEY,
};

/// A request the page made.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    Accounts,
    Sessions,
    Account(String),
    Profile(String, bool),
    Overview,
    Switch(String),
    Delete(String),
    AutoRotate(bool),
    Add(AddAccountInput),
    OAuthStart,
    OAuthComplete {
        flow_id: String,
        code: String,
        label: String,
    },
}

/// How an answer comes back.
#[derive(Clone, Debug)]
pub enum Answer<T> {
    Ready(T),
    /// Never: the request stays in flight.
    Pending,
}

impl<T: Clone + Send + 'static> Answer<T> {
    fn future(&self) -> BoxFuture<'static, T> {
        match self {
            Answer::Ready(v) => futures::future::ready(v.clone()).boxed(),
            Answer::Pending => futures::future::pending().boxed(),
        }
    }
}

/// Ready on the second poll. The fixture's profile info comes back after
/// the session's account, as the live lookup (an Anthropic round trip, or
/// the server's cache after a slower `/api/accounts`) usually does in the
/// app: the session's answer replaces `account` whole (page.tsx:291), so
/// the profile merged over it is what stays, banner included.
struct YieldOnce(bool);

impl std::future::Future for YieldOnce {
    type Output = ();

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        if self.0 {
            return std::task::Poll::Ready(());
        }
        self.0 = true;
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

struct Inner {
    state: AccountsState,
    /// Overrides the state's answer to `GET /api/accounts`.
    accounts: Option<Answer<Result<Option<AccountsState>, String>>>,
    sessions: Answer<Result<Option<Value>, String>>,
    account: Answer<Result<AccountInfo, String>>,
    /// `None`: the state's active profile, described.
    profile: Option<Answer<Result<Option<ProfileInfo>, String>>>,
    overview: Answer<Result<CostOverview, String>>,
    /// Overrides every write's answer.
    mutation: Option<Answer<Mutation>>,
    add: Option<Answer<Result<Option<AccountsState>, String>>>,
    oauth_start: Answer<Result<OAuthFlow, String>>,
    /// Overrides the exchange's rule (an on-hold refusal, CC 2.1.330).
    oauth_complete: Option<Answer<Result<Option<AccountsState>, OAuthError>>>,
    calls: Vec<Call>,
    next_id: u32,
}

/// The page's data from memory (cheap to clone: the clones share it).
#[derive(Clone)]
pub struct FixtureUsageData {
    inner: Arc<Mutex<Inner>>,
}

const DAY: f64 = 86_400_000.0;

/// The demo's first live session.
pub const DEMO_SESSION: &str = "3f2a9c81-0001-4000-a000-000000000000";

/// The placeholder sign-in page the fixture's flow hands out.
pub const DEMO_AUTH_URL: &str = "https://claude.ai/oauth/authorize?code=true&client_id=demo-client&response_type=code&redirect_uri=https%3A%2F%2Fconsole.anthropic.com%2Foauth%2Fcode%2Fcallback&scope=user%3Ainference&state=demo-state";

/// The code the fixture's exchange refuses.
pub const BAD_CODE: &str = "expired#state";

fn profile(id: &str, label: &str, kind: &str, preview: &str) -> PublicProfile {
    PublicProfile {
        id: id.into(),
        label: label.into(),
        kind: kind.into(),
        secret_preview: preview.into(),
        created_at: json!("2026-11-02T09:14:00.000Z"),
        bedrock: None,
    }
}

/// The demo's accounts: three profiles, the first active.
pub fn demo_accounts() -> AccountsState {
    let mut bedrock = profile(
        "acc_7c1e0b44",
        "AWS Bedrock (us-east-1)",
        "bedrock",
        "us-east-1 \u{b7} profile work-sso",
    );
    bedrock.bedrock =
        Some(json!({"auth": "aws-profile", "region": "us-east-1", "awsProfile": "work-sso"}));
    AccountsState {
        profiles: vec![
            profile(
                "acc_3f2a9c81",
                "Personal Max",
                "oauth-token",
                "\u{2026}f3Qa",
            ),
            profile("acc_51d0e9a2", "Work API", "api-key", "\u{2026}9xZk"),
            bedrock,
        ],
        active_profile_id: Some("acc_3f2a9c81".into()),
        auto_rotate_on_rate_limit: false,
    }
}

/// The demo session's `accountInfo()`.
pub fn demo_account() -> AccountInfo {
    AccountInfo {
        email: Some("demo@example.com".into()),
        organization: Some("Demo Org".into()),
        subscription_type: Some("max".into()),
        token_source: Some("claude.ai".into()),
        api_key_source: None,
        api_provider: Some("firstParty".into()),
        from_active_profile: None,
    }
}

/// A profile's info, as `/api/accounts/profile` describes it.
pub fn describe(p: &PublicProfile) -> ProfileInfo {
    let oauth = p.kind == "oauth-token";
    ProfileInfo {
        provider: Some(
            if p.kind == "bedrock" {
                "bedrock"
            } else {
                "firstParty"
            }
            .into(),
        ),
        profile_id: p.id.clone(),
        profile_label: p.label.clone(),
        profile_kind: p.kind.clone(),
        bedrock_summary: (p.kind == "bedrock").then(|| p.secret_preview.clone()),
        email: oauth.then(|| "demo@example.com".into()),
        organization_uuid: oauth.then(|| "9b2f6a1e-4c3d-4e5f-8a7b-0c1d2e3f4a5b".into()),
        subscription_type: oauth.then(|| "max".into()),
        errored: false,
        error: None,
    }
}

/// A demo project: `(dir key, label, cwd, workspace, weight, account)`.
type DemoProject = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    f64,
    &'static str,
);

/// The demo's projects.
const PROJECTS: [DemoProject; 10] = [
    (
        "-Users-demo-src-claudius",
        "Claudius",
        "/Users/demo/src/claudius",
        Some("wks_3f2a9c81d0e4"),
        3.1,
        "acc_3f2a9c81",
    ),
    (
        "-Users-demo-src-api-gateway",
        "api-gateway",
        "/Users/demo/src/api-gateway",
        Some("wks_77ab01c2e3f4"),
        1.9,
        "acc_51d0e9a2",
    ),
    (
        "-Users-demo-src-infra-terraform",
        "~/src/infra-terraform",
        "/Users/demo/src/infra-terraform",
        None,
        1.2,
        "acc_7c1e0b44",
    ),
    (
        "-Users-demo-src-design-system",
        "design-system",
        "/Users/demo/src/design-system",
        Some("wks_0d9e8f7a6b5c"),
        0.9,
        "acc_3f2a9c81",
    ),
    (
        "-Users-demo-notebooks-ml",
        "~/notebooks/ml",
        "/Users/demo/notebooks/ml",
        None,
        0.7,
        UNPINNED_ACCOUNT_KEY,
    ),
    (
        "-Users-demo-scratch",
        "~/scratch",
        "/Users/demo/scratch",
        None,
        0.45,
        UNPINNED_ACCOUNT_KEY,
    ),
    (
        "-Users-demo-src-docs-site",
        "docs-site",
        "/Users/demo/src/docs-site",
        Some("wks_1a2b3c4d5e6f"),
        0.35,
        "acc_51d0e9a2",
    ),
    (
        "-Users-demo-src-mobile-app",
        "~/src/mobile-app",
        "/Users/demo/src/mobile-app",
        None,
        0.3,
        "acc_old_trial",
    ),
    (
        "-Users-demo-Downloads-repro-bug",
        "~/Downloads/repro-bug",
        "/Users/demo/Downloads/repro-bug",
        None,
        0.12,
        UNPINNED_ACCOUNT_KEY,
    ),
    (
        "-Users-demo-dotfiles",
        "~/dotfiles",
        "/Users/demo/dotfiles",
        None,
        0.05,
        "acc_3f2a9c81",
    ),
];

/// The demo's account labels.
fn account_label(key: &str) -> (&'static str, bool) {
    match key {
        "acc_3f2a9c81" => ("Personal Max", false),
        "acc_51d0e9a2" => ("Work API", false),
        "acc_7c1e0b44" => ("AWS Bedrock (us-east-1)", false),
        "acc_old_trial" => ("Old trial", true),
        _ => ("No profile", false),
    }
}

/// The demo overview at `now_ms`: 95 days of spend over ten projects and
/// five accounts (one removed, plus the unpinned bucket), ending today.
pub fn demo_overview(now_ms: f64) -> CostOverview {
    let tz = chrono::Local;
    let today = chrono::TimeZone::timestamp_millis_opt(&tz, now_ms as i64)
        .single()
        .map(|d| d.date_naive())
        .unwrap_or_default();
    let mut days = Vec::new();
    let mut proj_usd = [0.0f64; PROJECTS.len()];
    let mut proj_sessions = [0.0f64; PROJECTS.len()];
    let mut proj_seen = [0.0f64; PROJECTS.len()];
    let mut acct: Vec<(String, f64, f64, f64)> = Vec::new();
    let (mut total, mut today_usd, mut week, mut month) = (0.0, 0.0, 0.0, 0.0);
    for back in (0..95u32).rev() {
        if back % 17 == 9 {
            continue;
        }
        let Some(date) = today.checked_sub_days(chrono::Days::new(u64::from(back))) else {
            continue;
        };
        let weekend = matches!(
            chrono::Datelike::weekday(&date),
            chrono::Weekday::Sat | chrono::Weekday::Sun
        );
        let mut day = OverviewDay {
            date: day_key(date),
            ..OverviewDay::default()
        };
        for (i, p) in PROJECTS.iter().enumerate() {
            let seed = (back * 31 + i as u32 * 17) % 23;
            // Each project works some days, less on weekends.
            if !seed.is_multiple_of(2 + i as u32 % 3) && !(i == 0 && !weekend) {
                continue;
            }
            let shape = 0.4 + f64::from(seed) / 23.0 + if back % 11 == 3 { 1.6 } else { 0.0 };
            let usd = ((p.4 * shape * if weekend { 0.3 } else { 1.0 }) * 1000.0).round() / 1000.0;
            if usd <= 0.0 {
                continue;
            }
            day.by_project.push((p.0.to_owned(), usd));
            match day.by_account.iter_mut().find(|(k, _)| k == p.5) {
                Some((_, v)) => *v += usd,
                None => day.by_account.push((p.5.to_owned(), usd)),
            }
            proj_usd[i] += usd;
            proj_sessions[i] += 1.0;
            let seen = now_ms - f64::from(back) * DAY;
            proj_seen[i] = proj_seen[i].max(seen);
            match acct.iter_mut().find(|a| a.0 == p.5) {
                Some(a) => {
                    a.1 += usd;
                    a.2 += 1.0;
                    a.3 = a.3.max(seen);
                }
                None => acct.push((p.5.to_owned(), usd, 1.0, seen)),
            }
            day.usd += usd;
        }
        total += day.usd;
        if back == 0 {
            today_usd += day.usd;
        }
        if back < 7 {
            week += day.usd;
        }
        if back < 30 {
            month += day.usd;
        }
        if !day.by_project.is_empty() {
            days.push(day);
        }
    }
    let mut projects: Vec<OverviewProject> = PROJECTS
        .iter()
        .enumerate()
        .filter(|(i, _)| proj_usd[*i] > 0.0)
        .map(|(i, p)| OverviewProject {
            key: p.0.into(),
            label: p.1.into(),
            cwd: Some(p.2.into()),
            workspace_id: p.3.map(str::to_owned),
            usd: proj_usd[i],
            sessions: proj_sessions[i],
            last_seen_ms: proj_seen[i],
        })
        .collect();
    projects.sort_by(|a, b| b.usd.total_cmp(&a.usd));
    let mut accounts: Vec<OverviewAccount> = acct
        .into_iter()
        .map(|(key, usd, sessions, seen)| {
            let (label, removed) = account_label(&key);
            OverviewAccount {
                account_id: (key != UNPINNED_ACCOUNT_KEY).then(|| key.clone()),
                key,
                label: label.into(),
                removed,
                usd,
                sessions,
                last_seen_ms: seen,
            }
        })
        .collect();
    accounts.sort_by(|a, b| b.usd.total_cmp(&a.usd));
    CostOverview {
        generated_at: now_ms,
        total_usd: total,
        today_usd,
        week_usd: week,
        month_usd: month,
        days,
        projects,
        accounts,
        accounts_configured: 3.0,
        pricing_override_active: false,
    }
}

/// `Date.now()`.
pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

impl FixtureUsageData {
    /// A machine with no profiles, no live session and no spend.
    pub fn empty() -> Self {
        FixtureUsageData {
            inner: Arc::new(Mutex::new(Inner {
                state: AccountsState::default(),
                accounts: None,
                sessions: Answer::Ready(Ok(None)),
                account: Answer::Ready(Err("session not found".into())),
                profile: None,
                overview: Answer::Ready(Ok(CostOverview::default())),
                mutation: None,
                add: None,
                oauth_start: Answer::Ready(Ok(OAuthFlow {
                    flow_id: "flow_demo_0001".into(),
                    auth_url: DEMO_AUTH_URL.into(),
                })),
                oauth_complete: None,
                calls: Vec::new(),
                next_id: 0,
            })),
        }
    }

    /// The demo machine at `now_ms`: three profiles, a live session, spend.
    pub fn demo_at(now_ms: f64) -> Self {
        let f = FixtureUsageData::empty();
        {
            let mut i = f.lock();
            i.state = demo_accounts();
            i.sessions = Answer::Ready(Ok(Some(json!({
                "id": DEMO_SESSION, "cwd": "/Users/demo/src/claudius", "model": "claude-opus-4-5"
            }))));
            i.account = Answer::Ready(Ok(demo_account()));
            i.overview = Answer::Ready(Ok(demo_overview(now_ms)));
        }
        f
    }

    /// The demo machine now.
    pub fn demo() -> Self {
        FixtureUsageData::demo_at(now_ms())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The accounts the store holds now.
    pub fn state(&self) -> AccountsState {
        self.lock().state.clone()
    }
    pub fn set_state(&self, s: AccountsState) {
        self.lock().state = s;
    }
    pub fn set_accounts(&self, a: Option<Answer<Result<Option<AccountsState>, String>>>) {
        self.lock().accounts = a;
    }
    pub fn set_sessions(&self, a: Answer<Result<Option<Value>, String>>) {
        self.lock().sessions = a;
    }
    pub fn set_account(&self, a: Answer<Result<AccountInfo, String>>) {
        self.lock().account = a;
    }
    pub fn set_profile(&self, a: Option<Answer<Result<Option<ProfileInfo>, String>>>) {
        self.lock().profile = a;
    }
    pub fn set_overview(&self, a: Answer<Result<CostOverview, String>>) {
        self.lock().overview = a;
    }
    pub fn set_mutation(&self, a: Option<Answer<Mutation>>) {
        self.lock().mutation = a;
    }
    pub fn set_add(&self, a: Option<Answer<Result<Option<AccountsState>, String>>>) {
        self.lock().add = a;
    }
    pub fn set_oauth_start(&self, a: Answer<Result<OAuthFlow, String>>) {
        self.lock().oauth_start = a;
    }
    pub fn set_oauth_complete(&self, a: Option<Answer<Result<Option<AccountsState>, OAuthError>>>) {
        self.lock().oauth_complete = a;
    }

    /// The requests so far, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.lock().calls.clone()
    }

    /// How many requests matched `f`.
    pub fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.lock().calls.iter().filter(|c| f(c)).count()
    }
}

/// A new profile's public view, as the store writes it.
fn added(i: &mut Inner, label: &str, kind: AccountKind, preview: String) -> AccountsState {
    i.next_id += 1;
    let id = format!("acc_new{:04}", i.next_id);
    i.state.profiles.push(PublicProfile {
        id: id.clone(),
        label: label.to_owned(),
        kind: kind.id().into(),
        secret_preview: preview,
        created_at: json!("2026-12-06T11:30:00.000Z"),
        bedrock: None,
    });
    // The first profile becomes active.
    if i.state.active_profile_id.is_none() {
        i.state.active_profile_id = Some(id);
    }
    i.state.clone()
}

/// `previewSecret`: the last four characters.
fn preview(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.is_empty() {
        String::new()
    } else if chars.len() <= 4 {
        "\u{2022}".repeat(chars.len())
    } else {
        format!(
            "\u{2026}{}",
            chars[chars.len() - 4..].iter().collect::<String>()
        )
    }
}

impl UsageData for FixtureUsageData {
    fn accounts(&self) -> UsageFuture<Option<AccountsState>> {
        let mut i = self.lock();
        i.calls.push(Call::Accounts);
        match &i.accounts {
            Some(a) => a.future(),
            None => futures::future::ready(Ok(Some(i.state.clone()))).boxed(),
        }
    }

    fn sessions(&self) -> UsageFuture<Option<Value>> {
        let mut i = self.lock();
        i.calls.push(Call::Sessions);
        i.sessions.future()
    }

    fn account(&self, session_id: &str) -> UsageFuture<AccountInfo> {
        let mut i = self.lock();
        i.calls.push(Call::Account(session_id.to_owned()));
        i.account.future()
    }

    fn profile(&self, id: &str, refresh: bool) -> UsageFuture<Option<ProfileInfo>> {
        let mut i = self.lock();
        i.calls.push(Call::Profile(id.to_owned(), refresh));
        let answer = match &i.profile {
            Some(a) => a.future(),
            None => {
                let info = i.state.profiles.iter().find(|p| p.id == id).map(describe);
                futures::future::ready(Ok(info)).boxed()
            }
        };
        async move {
            YieldOnce(false).await;
            answer.await
        }
        .boxed()
    }

    fn overview(&self) -> UsageFuture<CostOverview> {
        let mut i = self.lock();
        i.calls.push(Call::Overview);
        i.overview.future()
    }

    fn switch(&self, id: &str) -> BoxFuture<'static, Mutation> {
        let mut i = self.lock();
        i.calls.push(Call::Switch(id.to_owned()));
        if let Some(a) = &i.mutation {
            return a.future();
        }
        let m = if i.state.profiles.iter().any(|p| p.id == id) {
            i.state.active_profile_id = Some(id.to_owned());
            Mutation::State(Some(i.state.clone()))
        } else {
            Mutation::Refused("profile not found".into())
        };
        futures::future::ready(m).boxed()
    }

    fn delete(&self, id: &str) -> BoxFuture<'static, Mutation> {
        let mut i = self.lock();
        i.calls.push(Call::Delete(id.to_owned()));
        if let Some(a) = &i.mutation {
            return a.future();
        }
        i.state.profiles.retain(|p| p.id != id);
        if i.state.active_profile_id.as_deref() == Some(id) {
            i.state.active_profile_id = i.state.profiles.first().map(|p| p.id.clone());
        }
        futures::future::ready(Mutation::State(Some(i.state.clone()))).boxed()
    }

    fn set_auto_rotate(&self, on: bool) -> BoxFuture<'static, Mutation> {
        let mut i = self.lock();
        i.calls.push(Call::AutoRotate(on));
        if let Some(a) = &i.mutation {
            return a.future();
        }
        i.state.auto_rotate_on_rate_limit = on;
        futures::future::ready(Mutation::State(Some(i.state.clone()))).boxed()
    }

    fn add(&self, input: &AddAccountInput) -> UsageFuture<Option<AccountsState>> {
        let mut i = self.lock();
        i.calls.push(Call::Add(input.clone()));
        if let Some(a) = &i.add {
            return a.future();
        }
        let label = claudius_agent::js::trim(&input.label).to_owned();
        let preview = match input.kind {
            AccountKind::Bedrock => {
                let b = input.bedrock.clone().unwrap_or_default();
                let s = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
                let region = s("region");
                let mut parts: Vec<String> = Vec::new();
                if !region.is_empty() {
                    parts.push(region);
                }
                parts.push(match s("auth").as_str() {
                    "aws-profile" => format!("profile {}", s("awsProfile")),
                    "access-keys" => "access keys".into(),
                    "bearer-token" => "API key".into(),
                    _ => "ambient AWS env".into(),
                });
                parts.join(" \u{b7} ")
            }
            _ => preview(input.secret.as_deref().unwrap_or("")),
        };
        let state = added(&mut i, &label, input.kind, preview);
        futures::future::ready(Ok(Some(state))).boxed()
    }

    fn oauth_start(&self) -> UsageFuture<OAuthFlow> {
        let mut i = self.lock();
        i.calls.push(Call::OAuthStart);
        i.oauth_start.future()
    }

    fn oauth_complete(&self, flow_id: &str, code: &str, label: &str) -> OAuthFuture {
        let mut i = self.lock();
        i.calls.push(Call::OAuthComplete {
            flow_id: flow_id.to_owned(),
            code: code.to_owned(),
            label: label.to_owned(),
        });
        if let Some(a) = &i.oauth_complete {
            return a.future();
        }
        if code == BAD_CODE {
            return futures::future::ready(Err(OAuthError::new(
                "OAuth flow expired or unknown \u{2014} start sign-in again",
            )))
            .boxed();
        }
        let label = claudius_agent::js::trim(label).to_owned();
        let state = added(
            &mut i,
            &label,
            AccountKind::OauthToken,
            "\u{2026}demo".into(),
        );
        futures::future::ready(Ok(Some(state))).boxed()
    }
}
