//! `lib/server/api-connectivity.ts` (CC 2.1.331 parity): the API connectivity
//! section of `/doctor` (`GET /api/doctor/connectivity`).
//!
//! Sends one unauthenticated `GET ${ANTHROPIC_BASE_URL || https://api.anthropic.com}/api/hello`
//! with a 10 s timeout, reports the HTTP status or error, a line naming the
//! network settings in play, and — when the test fails — the engine's
//! proxy/firewall/VPN pointer. Any answer from a custom host counts as
//! reachable; an Anthropic host must answer 200.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::fetch::{Fetch, HttpsClient, Request};
use crate::tls_cert_hint::{self, CertFailureCause};

pub const API_CONNECTIVITY_TIMEOUT_MS: u64 = 10_000;
const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
pub const NETWORK_HINT: &str = "A proxy, firewall, VPN or security software between this machine and the host can cause these results. See https://code.claude.com/docs/en/network-config";
const PROXY_VARS: [&str; 4] = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"];

static ANTHROPIC_HOST_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|\.)(anthropic\.com|claude\.ai|claude\.com)$").expect("anthropic host regex")
});

/// Result of the API connectivity test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiConnectivityReport {
    /// False when the test was skipped; `lines` then holds the reason.
    pub tested: bool,
    /// Every probe got the answer it expects (true when not tested).
    pub passed: bool,
    /// The engine's lines, without its `"- "` bullets.
    pub lines: Vec<String>,
    /// The engine's network pointer, when the test failed.
    pub hint: Option<String>,
}

impl ApiConnectivityReport {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("tested".into(), json!(self.tested));
        m.insert("passed".into(), json!(self.passed));
        m.insert("lines".into(), json!(self.lines));
        if let Some(hint) = &self.hint {
            m.insert("hint".into(), json!(hint));
        }
        Value::Object(m)
    }
}

/// Failure from a connectivity probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProbeError {
    Timeout,
    Failed {
        message: Option<String>,
        code: Option<String>,
        ca_trust: Option<CertFailureCause>,
    },
}

fn truthy(v: Option<&String>) -> bool {
    v.is_some_and(|s| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

fn non_empty(env: &HashMap<String, String>, key: &str) -> bool {
    env.get(key).is_some_and(|v| !v.is_empty())
}

/// `apiConnectivitySkipReason(env, { managedSettingsDidNotLoad })`.
pub fn api_connectivity_skip_reason(
    env: &HashMap<String, String>,
    managed_settings_did_not_load: bool,
) -> Option<String> {
    if truthy(env.get("CLAUDE_CODE_USE_BEDROCK"))
        || truthy(env.get("CLAUDE_CODE_USE_VERTEX"))
        || truthy(env.get("CLAUDE_CODE_USE_FOUNDRY"))
    {
        return Some(
            "Not tested: this session uses a cloud provider or a gateway, or your settings name a gateway, not the Anthropic API"
                .into(),
        );
    }
    if managed_settings_did_not_load {
        return Some(
            "Not tested: a managed settings source did not load, so Claude Code sends no test request"
                .into(),
        );
    }
    if non_empty(env, "ANTHROPIC_UNIX_SOCKET") {
        return Some(
            "Not tested: API requests go through ANTHROPIC_UNIX_SOCKET, which this test does not use"
                .into(),
        );
    }
    if non_empty(env, "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC") {
        return Some("Not tested: CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC is set".into());
    }
    if env.get("NODE_USE_ENV_PROXY").map(String::as_str) != Some("1")
        && let Some(proxy) = PROXY_VARS.iter().find(|&&k| non_empty(env, k))
    {
        return Some(format!(
            "Not tested: API requests go through {proxy}, which this test does not use"
        ));
    }
    None
}

fn host_label(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    ANTHROPIC_HOST_RE.is_match(host).then(|| host.to_owned())
}

fn format_timeout_secs(timeout_ms: u64) -> String {
    if timeout_ms % 1000 == 0 {
        (timeout_ms / 1000).to_string()
    } else {
        format!("{}", timeout_ms as f64 / 1000.0)
    }
}

/// Run the API connectivity test (or say why not) against `env` using an
/// injected probe function.
pub async fn run_api_connectivity<F, Fut>(
    env: &HashMap<String, String>,
    managed_settings_did_not_load: bool,
    timeout_ms: u64,
    probe: F,
) -> ApiConnectivityReport
where
    F: FnOnce(String, u64) -> Fut,
    Fut: Future<Output = Result<u16, ProbeError>>,
{
    if let Some(skip) = api_connectivity_skip_reason(env, managed_settings_did_not_load) {
        return ApiConnectivityReport {
            tested: false,
            passed: true,
            lines: vec![skip],
            hint: None,
        };
    }

    let raw_base = env
        .get("ANTHROPIC_BASE_URL")
        .filter(|s| !s.is_empty())
        .map(String::as_str);
    let base_url = raw_base.unwrap_or(DEFAULT_BASE_URL).trim_end_matches('/');
    let url = format!("{base_url}/api/hello");
    let anthropic_host = host_label(&url);
    let label = format!(
        "API ({})",
        anthropic_host.as_deref().unwrap_or("custom host")
    );

    let started = Instant::now();
    let (passed, result) = match probe(url, timeout_ms).await {
        Ok(status) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            let unexpected = status != 200 && anthropic_host.is_some();
            let suffix = if unexpected { " (expected 200)" } else { "" };
            (
                !unexpected,
                format!(
                    "answered HTTP {status} in {} ms{suffix}",
                    elapsed_ms.round() as u64
                ),
            )
        }
        Err(ProbeError::Timeout) => (
            false,
            format!("no answer in {} s", format_timeout_secs(timeout_ms)),
        ),
        Err(ProbeError::Failed {
            message,
            code,
            ca_trust,
        }) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            let cause = ca_trust.or_else(|| code.as_deref().and_then(tls_cert_hint::cause_of_code));
            let cert_hint = tls_cert_hint::own_request_hint_for(cause);
            let msg = message.as_deref().filter(|s| !s.is_empty());
            let code_str = code.as_deref().filter(|s| !s.is_empty());
            let what = cert_hint.or(code_str).or(msg).unwrap_or("an unknown error");
            let code_suffix = match code_str {
                Some(c) if !what.contains(c) => format!(" ({c})"),
                _ => String::new(),
            };
            (
                false,
                format!(
                    "failed after {} ms: {what}{code_suffix}",
                    elapsed_ms.round() as u64
                ),
            )
        }
    };

    let base_desc = match raw_base {
        Some(b) if host_label(b).is_some() => "set to an Anthropic host",
        Some(_) => "set to a custom host",
        None => "not set",
    };
    let extra_ca = if non_empty(env, "NODE_EXTRA_CA_CERTS") {
        "set"
    } else {
        "not set"
    };
    let client_cert = if non_empty(env, "CLAUDE_CODE_CLIENT_CERT") {
        "set"
    } else {
        "not set"
    };
    let lines = vec![
        format!("{label}: {result}"),
        format!(
            "ANTHROPIC_BASE_URL: {base_desc} \u{00b7} NODE_EXTRA_CA_CERTS: {extra_ca} \u{00b7} CLAUDE_CODE_CLIENT_CERT: {client_cert}"
        ),
    ];

    ApiConnectivityReport {
        tested: true,
        passed,
        lines,
        hint: (!passed).then(|| NETWORK_HINT.to_owned()),
    }
}

/// Probe `url` using [`HttpsClient`] with `User-Agent: claudius-doctor` and a
/// `timeout_ms` deadline.
pub async fn probe_with_https_client(
    https: &Arc<HttpsClient>,
    url: String,
    timeout_ms: u64,
) -> Result<u16, ProbeError> {
    let req = Request {
        method: "GET".into(),
        url,
        headers: vec![("User-Agent".into(), "claudius-doctor".into())],
        body: None,
    };
    match tokio::time::timeout(Duration::from_millis(timeout_ms), https.fetch(&req)).await {
        Ok(Ok(res)) => Ok(res.status),
        Ok(Err(e)) => Err(ProbeError::Failed {
            message: Some(e.message),
            code: e.code,
            ca_trust: e.ca_trust,
        }),
        Err(_) => Err(ProbeError::Timeout),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn skip_reasons_match_ts_priority() {
        assert_eq!(api_connectivity_skip_reason(&env_of(&[]), false), None);
        assert!(
            api_connectivity_skip_reason(&env_of(&[("CLAUDE_CODE_USE_BEDROCK", "1")]), false)
                .unwrap()
                .contains("cloud provider or a gateway")
        );
        assert!(
            api_connectivity_skip_reason(&env_of(&[("CLAUDE_CODE_USE_VERTEX", "true")]), false)
                .unwrap()
                .contains("cloud provider or a gateway")
        );
        assert!(
            api_connectivity_skip_reason(&env_of(&[("CLAUDE_CODE_USE_FOUNDRY", "YES")]), false)
                .unwrap()
                .contains("cloud provider or a gateway")
        );
        assert!(
            api_connectivity_skip_reason(&env_of(&[]), true)
                .unwrap()
                .contains("managed settings source did not load")
        );
        assert!(
            api_connectivity_skip_reason(
                &env_of(&[("ANTHROPIC_UNIX_SOCKET", "/tmp/a.sock")]),
                false
            )
            .unwrap()
            .contains("ANTHROPIC_UNIX_SOCKET")
        );
        assert!(
            api_connectivity_skip_reason(
                &env_of(&[("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")]),
                false
            )
            .unwrap()
            .contains("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC")
        );
        assert_eq!(
            api_connectivity_skip_reason(&env_of(&[("HTTPS_PROXY", "http://proxy:8080")]), false)
                .as_deref(),
            Some("Not tested: API requests go through HTTPS_PROXY, which this test does not use")
        );
        // With NODE_USE_ENV_PROXY=1, proxy is used so do NOT skip.
        assert_eq!(
            api_connectivity_skip_reason(
                &env_of(&[
                    ("HTTPS_PROXY", "http://proxy:8080"),
                    ("NODE_USE_ENV_PROXY", "1"),
                ]),
                false
            ),
            None
        );
    }

    #[tokio::test]
    async fn anthropic_host_requires_200_custom_host_accepts_any_status() {
        let ok = run_api_connectivity(&env_of(&[]), false, 10_000, |url, _| async move {
            assert_eq!(url, "https://api.anthropic.com/api/hello");
            Ok(200)
        })
        .await;
        assert!(ok.tested && ok.passed && ok.hint.is_none());
        assert!(ok.lines[0].starts_with("API (api.anthropic.com): answered HTTP 200 in "));
        assert_eq!(
            ok.lines[1],
            "ANTHROPIC_BASE_URL: not set \u{00b7} NODE_EXTRA_CA_CERTS: not set \u{00b7} CLAUDE_CODE_CLIENT_CERT: not set"
        );

        let non_200 =
            run_api_connectivity(&env_of(&[]), false, 10_000, |_, _| async { Ok(503) }).await;
        assert!(non_200.tested && !non_200.passed && non_200.hint.as_deref() == Some(NETWORK_HINT));
        assert!(non_200.lines[0].contains("answered HTTP 503"));
        assert!(non_200.lines[0].ends_with("(expected 200)"));

        let custom = run_api_connectivity(
            &env_of(&[
                ("ANTHROPIC_BASE_URL", "https://gw.example.com/"),
                ("NODE_EXTRA_CA_CERTS", "/etc/ca.pem"),
            ]),
            false,
            10_000,
            |url, _| async move {
                assert_eq!(url, "https://gw.example.com/api/hello");
                Ok(404)
            },
        )
        .await;
        assert!(custom.tested && custom.passed && custom.hint.is_none());
        assert!(custom.lines[0].starts_with("API (custom host): answered HTTP 404 in "));
        assert!(!custom.lines[0].contains("expected 200"));
        assert_eq!(
            custom.lines[1],
            "ANTHROPIC_BASE_URL: set to a custom host \u{00b7} NODE_EXTRA_CA_CERTS: set \u{00b7} CLAUDE_CODE_CLIENT_CERT: not set"
        );
    }

    #[tokio::test]
    async fn timeout_and_tls_cert_errors_format_correctly() {
        let timed_out = run_api_connectivity(&env_of(&[]), false, 10_000, |_, _| async {
            Err(ProbeError::Timeout)
        })
        .await;
        assert!(timed_out.tested && !timed_out.passed);
        assert_eq!(
            timed_out.lines[0],
            "API (api.anthropic.com): no answer in 10 s"
        );
        assert_eq!(timed_out.hint.as_deref(), Some(NETWORK_HINT));

        let tls = run_api_connectivity(&env_of(&[]), false, 10_000, |_, _| async {
            Err(ProbeError::Failed {
                message: Some("fetch failed".into()),
                code: Some("SELF_SIGNED_CERT_IN_CHAIN".into()),
                ca_trust: Some(CertFailureCause::UntrustedCa),
            })
        })
        .await;
        assert!(tls.tested && !tls.passed);
        assert!(tls.lines[0].contains("TLS-inspecting proxy"));
        assert!(tls.lines[0].ends_with("(SELF_SIGNED_CERT_IN_CHAIN)"));
    }
}
