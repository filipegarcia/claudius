//! The wire shapes the Account page reads: the account switcher's public
//! state (`GET`/`PATCH`/`DELETE /api/accounts`, `lib/server/accounts-store.ts`
//! `readAccountsPublic`), the active profile's info (`GET
//! /api/accounts/profile`, `account-profile.ts`), a live session's
//! `accountInfo()` (`GET /api/account`), and the spend overview (`GET
//! /api/cost/overview`, `lib/shared/cost-overview.ts`). Every field
//! defaults, as the TS reads a missing one as `undefined` and draws on; the
//! static tables of `lib/shared/accounts.ts` and page.tsx's `PROVIDERS` are
//! here too.

use claudius_agent::js;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// A JSON number, or 0 for anything else (`null`, a missing key).
fn num<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(Value::deserialize(d)?.as_f64().unwrap_or(0.0))
}

/// `!!v`.
fn truthy<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(js::truthy(&Value::deserialize(d)?))
}

/// A JSON string, `String(v)` of any other value but `null` (what JSX
/// renders, and what `===` against a string id needs).
fn str_of<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => String::new(),
        v => js::to_string(Some(&v)),
    })
}

/// `v ?? …`: none for `null` / a missing key, else `String(v)`.
fn opt_str_of<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        v => Some(js::to_string(Some(&v))),
    })
}

/// A `{key: usd}` split, its keys in the JSON's order (`Object.entries`).
fn splits<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, f64)>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Object(m) => m
            .into_iter()
            .map(|(k, v)| (k, v.as_f64().unwrap_or(f64::NAN)))
            .collect(),
        _ => Vec::new(),
    })
}

// ---- lib/shared/accounts.ts -------------------------------------------------

/// `AccountKind`, in the Add form's `<select>` order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccountKind {
    OauthToken,
    ApiKey,
    Bedrock,
}

impl AccountKind {
    /// The `<select>`'s options, in order.
    pub const ALL: [AccountKind; 3] = [
        AccountKind::OauthToken,
        AccountKind::ApiKey,
        AccountKind::Bedrock,
    ];

    /// The wire value.
    pub fn id(self) -> &'static str {
        match self {
            AccountKind::OauthToken => "oauth-token",
            AccountKind::ApiKey => "api-key",
            AccountKind::Bedrock => "bedrock",
        }
    }

    /// The `<option>`'s text (page.tsx:947–949).
    pub fn option_label(self) -> &'static str {
        match self {
            AccountKind::OauthToken => "Subscription OAuth token (Pro / Max)",
            AccountKind::ApiKey => "API key (pay-per-token)",
            AccountKind::Bedrock => "Amazon Bedrock (AWS billing)",
        }
    }
}

/// `ACCOUNT_KIND_LABEL[kind]`: `undefined` (drawn as nothing) for a kind
/// the table doesn't have.
pub fn account_kind_label(kind: &str) -> &'static str {
    match kind {
        "oauth-token" => "Subscription (OAuth)",
        "api-key" => "API key",
        "bedrock" => "Amazon Bedrock",
        _ => "",
    }
}

/// `BedrockAuthMethod`, in `BEDROCK_AUTH_METHODS` order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BedrockAuth {
    AwsProfile,
    AccessKeys,
    BearerToken,
    Ambient,
}

impl BedrockAuth {
    /// `BEDROCK_AUTH_METHODS`.
    pub const ALL: [BedrockAuth; 4] = [
        BedrockAuth::AwsProfile,
        BedrockAuth::AccessKeys,
        BedrockAuth::BearerToken,
        BedrockAuth::Ambient,
    ];

    /// The wire value.
    pub fn id(self) -> &'static str {
        match self {
            BedrockAuth::AwsProfile => "aws-profile",
            BedrockAuth::AccessKeys => "access-keys",
            BedrockAuth::BearerToken => "bearer-token",
            BedrockAuth::Ambient => "ambient",
        }
    }

    /// `BEDROCK_AUTH_LABEL`.
    pub fn label(self) -> &'static str {
        match self {
            BedrockAuth::AwsProfile => "AWS profile (SSO / named profile)",
            BedrockAuth::AccessKeys => "Access key + secret",
            BedrockAuth::BearerToken => "Bedrock API key",
            BedrockAuth::Ambient => "Credentials already in the environment",
        }
    }
}

/// `BEDROCK_REGION_PREFIXES`.
pub const BEDROCK_REGION_PREFIXES: [&str; 6] = ["us", "eu", "apac", "jp", "au", "global"];

// ---- the account switcher -----------------------------------------------------

/// `PublicAccountProfile`: what a row of the list reads.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PublicProfile {
    #[serde(deserialize_with = "str_of")]
    pub id: String,
    #[serde(deserialize_with = "str_of")]
    pub label: String,
    #[serde(deserialize_with = "str_of")]
    pub kind: String,
    #[serde(deserialize_with = "str_of")]
    pub secret_preview: String,
    pub created_at: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bedrock: Option<Value>,
}

/// `AccountsState`, the answer of `GET /api/accounts` (and of `PATCH` /
/// `DELETE`; `POST` wraps it in `{state}`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountsState {
    pub profiles: Vec<PublicProfile>,
    #[serde(deserialize_with = "opt_str_of")]
    pub active_profile_id: Option<String>,
    #[serde(deserialize_with = "truthy")]
    pub auto_rotate_on_rate_limit: bool,
}

/// `{flowId, authUrl}`, the answer of `POST /api/accounts/oauth {action:
/// "start"}`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OAuthFlow {
    #[serde(deserialize_with = "str_of")]
    pub flow_id: String,
    #[serde(deserialize_with = "str_of")]
    pub auth_url: String,
}

/// The Add form's `<form>`s, as the body of `POST /api/accounts` (the key
/// order of page.tsx:696–717).
#[derive(Clone, Debug, PartialEq)]
pub struct AddAccountInput {
    pub label: String,
    pub kind: AccountKind,
    pub secret: Option<String>,
    /// The `bedrock` object, keys in order.
    pub bedrock: Option<Map<String, Value>>,
}

impl AddAccountInput {
    /// `JSON.stringify(input)`.
    pub fn to_json(&self) -> String {
        let mut m = Map::new();
        m.insert("label".into(), self.label.clone().into());
        m.insert("kind".into(), self.kind.id().into());
        if let Some(s) = &self.secret {
            m.insert("secret".into(), s.clone().into());
        }
        if let Some(b) = &self.bedrock {
            m.insert("bedrock".into(), Value::Object(b.clone()));
        }
        js::stringify(&Value::Object(m))
    }
}

// ---- the Account section --------------------------------------------------------

/// `AccountInfo["fromActiveProfile"]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FromProfile {
    pub label: String,
    pub kind: String,
    pub errored: bool,
    pub error: Option<String>,
}

/// `AccountInfo`: a live session's `accountInfo()` (`GET /api/account`),
/// with the active profile's info merged over it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountInfo {
    #[serde(deserialize_with = "opt_str_of")]
    pub email: Option<String>,
    #[serde(deserialize_with = "opt_str_of")]
    pub organization: Option<String>,
    #[serde(deserialize_with = "opt_str_of")]
    pub subscription_type: Option<String>,
    #[serde(deserialize_with = "opt_str_of")]
    pub token_source: Option<String>,
    #[serde(deserialize_with = "opt_str_of")]
    pub api_key_source: Option<String>,
    #[serde(deserialize_with = "opt_str_of")]
    pub api_provider: Option<String>,
    /// Never on the wire: only the profile merge sets it.
    #[serde(skip)]
    pub from_active_profile: Option<FromProfile>,
}

/// `AccountProfileInfoResponse["info"]`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProfileInfo {
    #[serde(deserialize_with = "opt_str_of")]
    pub provider: Option<String>,
    #[serde(deserialize_with = "str_of")]
    pub profile_id: String,
    #[serde(deserialize_with = "str_of")]
    pub profile_label: String,
    #[serde(deserialize_with = "str_of")]
    pub profile_kind: String,
    #[serde(deserialize_with = "opt_str_of")]
    pub bedrock_summary: Option<String>,
    #[serde(deserialize_with = "opt_str_of")]
    pub email: Option<String>,
    #[serde(deserialize_with = "opt_str_of")]
    pub organization_uuid: Option<String>,
    #[serde(deserialize_with = "opt_str_of")]
    pub subscription_type: Option<String>,
    #[serde(deserialize_with = "truthy")]
    pub errored: bool,
    #[serde(deserialize_with = "opt_str_of")]
    pub error: Option<String>,
}

impl AccountInfo {
    /// The profile effect's merge (page.tsx:240–262): the profile's values
    /// over the session's, `fromActiveProfile` from the profile.
    pub fn merged(prev: Option<&AccountInfo>, info: &ProfileInfo) -> AccountInfo {
        let prev_of = |f: fn(&AccountInfo) -> &Option<String>| prev.and_then(|p| f(p).clone());
        let or_prev = |v: &Option<String>, f: fn(&AccountInfo) -> &Option<String>| {
            v.clone().or_else(|| prev_of(f))
        };
        AccountInfo {
            api_provider: or_prev(&info.provider, |a| &a.api_provider),
            email: or_prev(&info.email, |a| &a.email),
            organization: or_prev(&info.organization_uuid, |a| &a.organization),
            subscription_type: or_prev(&info.subscription_type, |a| &a.subscription_type),
            token_source: if info.profile_kind == "oauth-token" {
                Some("account-switcher".into())
            } else {
                prev_of(|a| &a.token_source)
            },
            api_key_source: match info.profile_kind.as_str() {
                "api-key" => Some("account-switcher".into()),
                "bedrock" => Some(format!(
                    "AWS credentials ({})",
                    info.bedrock_summary
                        .as_deref()
                        .unwrap_or("account-switcher")
                )),
                _ => prev_of(|a| &a.api_key_source),
            },
            from_active_profile: Some(FromProfile {
                label: info.profile_label.clone(),
                kind: info.profile_kind.clone(),
                errored: info.errored,
                error: info.error.clone(),
            }),
        }
    }
}

/// One of page.tsx's `PROVIDERS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub label: &'static str,
    pub helper: &'static str,
    pub env_snippet: &'static str,
}

/// `PROVIDERS`, in order.
pub const PROVIDERS: [Provider; 6] = [
    Provider {
        id: "firstParty",
        label: "Anthropic API (default)",
        helper: "Use ANTHROPIC_API_KEY or sign in with Claude Code's OAuth.",
        env_snippet: "export ANTHROPIC_API_KEY=sk-ant-\u{2026}",
    },
    Provider {
        id: "bedrock",
        label: "Amazon Bedrock",
        helper: "Set CLAUDE_CODE_USE_BEDROCK=1 and configure AWS credentials (sso/role/keys).",
        env_snippet: "export CLAUDE_CODE_USE_BEDROCK=1\nexport AWS_REGION=us-east-1",
    },
    Provider {
        id: "vertex",
        label: "Google Vertex AI",
        helper: "Set CLAUDE_CODE_USE_VERTEX=1 and run `gcloud auth application-default login`.",
        env_snippet: "export CLAUDE_CODE_USE_VERTEX=1\nexport CLOUD_ML_REGION=us-east5\nexport ANTHROPIC_VERTEX_PROJECT_ID=your-project",
    },
    Provider {
        id: "foundry",
        label: "Microsoft Foundry",
        helper: "Set CLAUDE_CODE_USE_FOUNDRY=1 and configure Azure credentials.",
        env_snippet: "export CLAUDE_CODE_USE_FOUNDRY=1",
    },
    Provider {
        id: "anthropicAws",
        label: "Anthropic via AWS",
        helper: "Anthropic API hosted on AWS infra \u{2014} same env as firstParty.",
        env_snippet: "export ANTHROPIC_API_KEY=sk-ant-\u{2026}",
    },
    Provider {
        id: "mantle",
        label: "Mantle",
        helper: "Mantle-hosted relay \u{2014} see your org docs.",
        env_snippet: "# org-specific",
    },
];

/// The Logout section's `<pre>` (page.tsx:554; CC 2.1.347 — leads with
/// `claude auth logout` so MCP logins get revoked, keeps `rm` as a labelled
/// Linux/Windows fallback).
pub const LOGOUT_SNIPPET: &str = "# Anthropic sign-in (also revokes recent MCP server logins)\nclaude auth logout\n\n# Fallback without the claude CLI on PATH \u{2014} does NOT revoke MCP logins\n# Linux/Windows only \u{2014} on macOS the sign-in is in the Keychain\nrm ~/.claude/.credentials.json\n\n# API key (env)\nunset ANTHROPIC_API_KEY\n\n# Bedrock (uses AWS chain)\naws sso logout\n\n# Vertex (uses ADC)\ngcloud auth application-default revoke";

// ---- lib/shared/cost-overview.ts ------------------------------------------------

/// `UNPINNED_ACCOUNT_KEY`.
pub const UNPINNED_ACCOUNT_KEY: &str = "_unpinned";

/// `OverviewDay`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OverviewDay {
    #[serde(deserialize_with = "str_of")]
    pub date: String,
    #[serde(deserialize_with = "num")]
    pub usd: f64,
    #[serde(deserialize_with = "splits")]
    pub by_project: Vec<(String, f64)>,
    #[serde(deserialize_with = "splits")]
    pub by_account: Vec<(String, f64)>,
}

/// `OverviewProject`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OverviewProject {
    #[serde(deserialize_with = "str_of")]
    pub key: String,
    #[serde(deserialize_with = "str_of")]
    pub label: String,
    #[serde(deserialize_with = "opt_str_of")]
    pub cwd: Option<String>,
    #[serde(deserialize_with = "opt_str_of")]
    pub workspace_id: Option<String>,
    #[serde(deserialize_with = "num")]
    pub usd: f64,
    #[serde(deserialize_with = "num")]
    pub sessions: f64,
    #[serde(deserialize_with = "num")]
    pub last_seen_ms: f64,
}

/// `OverviewAccount`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OverviewAccount {
    #[serde(deserialize_with = "str_of")]
    pub key: String,
    #[serde(deserialize_with = "str_of")]
    pub label: String,
    #[serde(deserialize_with = "opt_str_of")]
    pub account_id: Option<String>,
    #[serde(deserialize_with = "truthy")]
    pub removed: bool,
    #[serde(deserialize_with = "num")]
    pub usd: f64,
    #[serde(deserialize_with = "num")]
    pub sessions: f64,
    #[serde(deserialize_with = "num")]
    pub last_seen_ms: f64,
}

/// `CostOverview`, the answer of `GET /api/cost/overview`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CostOverview {
    #[serde(deserialize_with = "num")]
    pub generated_at: f64,
    #[serde(deserialize_with = "num")]
    pub total_usd: f64,
    #[serde(deserialize_with = "num")]
    pub today_usd: f64,
    #[serde(deserialize_with = "num")]
    pub week_usd: f64,
    #[serde(deserialize_with = "num")]
    pub month_usd: f64,
    pub days: Vec<OverviewDay>,
    pub projects: Vec<OverviewProject>,
    pub accounts: Vec<OverviewAccount>,
    #[serde(deserialize_with = "num")]
    pub accounts_configured: f64,
    #[serde(deserialize_with = "truthy")]
    pub pricing_override_active: bool,
}
