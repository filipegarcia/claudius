//! `lib/shared/telemetry-env.ts` (D22): the env keys a project / local
//! `settings.json` sets that Claude Code ignores at those scopes, for the
//! doctor. Keys come back in `Object.keys` order, spelled as stored.
//! Replayed against the TS in `tests/prompt_audit_golden.rs`.

use std::collections::HashMap;

use claudius_agent::js;
use serde_json::Value;

use crate::js_string;

/// `Object.keys(env)` for a value that passed `!env || typeof env !==
/// "object"` (an object or an array; `None` otherwise).
fn keys(env: Option<&Value>) -> Option<Vec<String>> {
    match env? {
        Value::Object(m) => Some(
            js::own_keys_order(m)
                .into_iter()
                .map(|(k, _)| k.clone())
                .collect(),
        ),
        Value::Array(items) => Some((0..items.len()).map(|i| i.to_string()).collect()),
        _ => None,
    }
}

/// `/^otel_/i.test(k)`: no `u` flag, so only ASCII letters fold.
fn otel_prefix(k: &str) -> bool {
    k.len() >= 5 && k.as_bytes()[..5].eq_ignore_ascii_case(b"otel_")
}

/// `ignoredTelemetryEnvKeys(env)`: `OTEL_*` (any case) and keys whose
/// `toUpperCase()` is `CLAUDE_CODE_ENABLE_TELEMETRY`.
pub fn ignored_telemetry_env_keys(env: Option<&Value>) -> Vec<String> {
    keys(env)
        .unwrap_or_default()
        .into_iter()
        .filter(|k| otel_prefix(k) || js_string::to_upper(k) == "CLAUDE_CODE_ENABLE_TELEMETRY")
        .collect()
}

/// `ignoredAttachmentsEnvKeys(env)`: keys whose `toUpperCase()` is
/// `CLAUDE_CODE_DISABLE_ATTACHMENTS` (so `ı` and `ſ` spell it too).
pub fn ignored_attachments_env_keys(env: Option<&Value>) -> Vec<String> {
    keys(env)
        .unwrap_or_default()
        .into_iter()
        .filter(|k| js_string::to_upper(k) == "CLAUDE_CODE_DISABLE_ATTACHMENTS")
        .collect()
}

/// Format a list of strings with English conjunction (`Intl.ListFormat("en")`):
/// `["a"]` → `"a"`, `["a", "b"]` → `"a and b"`, `["a", "b", "c"]` → `"a, b, and c"`.
fn format_en_list(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => format!("{} and {}", items[0], items[1]),
        _ => {
            let last = &items[items.len() - 1];
            format!("{}, and {last}", items[..items.len() - 1].join(", "))
        }
    }
}

/// CC 2.1.328 — `otelEndpointNotices(env)`.
/// Returns at most one notice when an OpenTelemetry OTLP exporter is enabled
/// without an endpoint (and/or protocol), or `[]`.
pub fn otel_endpoint_notices(env: &HashMap<String, String>) -> Vec<String> {
    let on = |v: Option<&String>| {
        v.is_some_and(|s| {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
    };
    let non_empty = |k: &str| env.get(k).is_some_and(|v| !v.is_empty());

    if !on(env.get("CLAUDE_CODE_ENABLE_TELEMETRY")) || non_empty("ENABLE_BETA_TRACING_DETAILED") {
        return Vec::new();
    }

    const SIGNALS: [(&str, &str); 3] = [
        ("metrics", "METRICS"),
        ("logs", "LOGS"),
        ("traces", "TRACES"),
    ];

    let traces_beta = on(env
        .get("CLAUDE_CODE_ENHANCED_TELEMETRY_BETA")
        .or_else(|| env.get("ENABLE_ENHANCED_TELEMETRY_BETA")));

    let own_endpoint =
        |sig_upper: &str| non_empty(&format!("OTEL_EXPORTER_OTLP_{sig_upper}_ENDPOINT"));

    let fix = |sigs: &[(&str, &str)]| {
        let ep_vars: Vec<String> = sigs
            .iter()
            .map(|(_, u)| format!("OTEL_EXPORTER_OTLP_{u}_ENDPOINT"))
            .collect();
        let exp_vars: Vec<String> = sigs
            .iter()
            .map(|(_, u)| format!("OTEL_{u}_EXPORTER"))
            .collect();
        format!(
            "Set OTEL_EXPORTER_OTLP_ENDPOINT or {}, or take otlp out of {}. Then restart Claude Code.",
            format_en_list(&ep_vars),
            format_en_list(&exp_vars),
        )
    };

    let otlp: Vec<(&str, &str)> = SIGNALS
        .into_iter()
        .filter(|&(name, upper)| {
            (name != "traces" || traces_beta)
                && env
                    .get(&format!("OTEL_{upper}_EXPORTER"))
                    .is_some_and(|v| v.split(',').any(|e| e.trim() == "otlp"))
        })
        .collect();

    let no_endpoint: Vec<(&str, &str)> = if non_empty("OTEL_EXPORTER_OTLP_ENDPOINT") {
        Vec::new()
    } else {
        otlp.iter()
            .copied()
            .filter(|&(_, upper)| !own_endpoint(upper))
            .collect()
    };

    let no_protocol: Vec<(&str, &str)> = if non_empty("OTEL_EXPORTER_OTLP_PROTOCOL") {
        Vec::new()
    } else {
        no_endpoint
            .iter()
            .copied()
            .filter(|&(_, upper)| !non_empty(&format!("OTEL_EXPORTER_OTLP_{upper}_PROTOCOL")))
            .collect()
    };

    if !no_protocol.is_empty() {
        let outcome = if no_protocol[0].0 == "traces" {
            "metrics and traces aren't sent"
        } else {
            "telemetry can't start"
        };
        let names: Vec<String> = no_protocol.iter().map(|(n, _)| (*n).to_owned()).collect();
        return vec![format!(
            "OpenTelemetry: No endpoint or protocol is set for {}, so {outcome}. {}",
            format_en_list(&names),
            fix(&no_protocol),
        )];
    }

    if !no_endpoint.is_empty() && otlp.iter().any(|&(_, u)| own_endpoint(u)) {
        let names: Vec<String> = no_endpoint.iter().map(|(n, _)| (*n).to_owned()).collect();
        return vec![format!(
            "OpenTelemetry: No endpoint is set for {}, so they go to localhost, where they're lost unless a collector is running. {}",
            format_en_list(&names),
            fix(&no_endpoint),
        )];
    }

    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matches() {
        let env = json!({"OTEL_X": "1", "otel_y": "1", "OTELX": "1", "Claude_Code_Enable_Telemetry": "1",
            "claude_code_dısable_attachmentſ": "1", "PATH": "x"});
        assert_eq!(
            ignored_telemetry_env_keys(Some(&env)),
            ["OTEL_X", "otel_y", "Claude_Code_Enable_Telemetry"]
        );
        assert_eq!(
            ignored_attachments_env_keys(Some(&env)),
            ["claude_code_dısable_attachmentſ"]
        );
        assert!(ignored_telemetry_env_keys(Some(&json!("OTEL_X"))).is_empty());
        assert!(ignored_telemetry_env_keys(None).is_empty());
    }

    fn env_of(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn otel_notices_no_endpoint_or_protocol() {
        // Telemetry off -> empty
        assert!(otel_endpoint_notices(&env_of(&[("OTEL_METRICS_EXPORTER", "otlp")])).is_empty());

        // Telemetry on, metrics + logs otlp, no endpoint/protocol
        let notices = otel_endpoint_notices(&env_of(&[
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
            ("OTEL_METRICS_EXPORTER", "otlp"),
            ("OTEL_LOGS_EXPORTER", "console, otlp"),
        ]));
        assert_eq!(notices.len(), 1);
        assert_eq!(
            notices[0],
            "OpenTelemetry: No endpoint or protocol is set for metrics and logs, so telemetry can't start. Set OTEL_EXPORTER_OTLP_ENDPOINT or OTEL_EXPORTER_OTLP_METRICS_ENDPOINT and OTEL_EXPORTER_OTLP_LOGS_ENDPOINT, or take otlp out of OTEL_METRICS_EXPORTER and OTEL_LOGS_EXPORTER. Then restart Claude Code."
        );

        // Traces only with beta -> different outcome copy
        let traces = otel_endpoint_notices(&env_of(&[
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "true"),
            ("CLAUDE_CODE_ENHANCED_TELEMETRY_BETA", "1"),
            ("OTEL_TRACES_EXPORTER", "otlp"),
        ]));
        assert_eq!(traces.len(), 1);
        assert!(traces[0].contains("so metrics and traces aren't sent."));

        // Protocol set + another signal has its own endpoint -> localhost warning
        let localhost = otel_endpoint_notices(&env_of(&[
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "yes"),
            ("OTEL_METRICS_EXPORTER", "otlp"),
            ("OTEL_LOGS_EXPORTER", "otlp"),
            ("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc"),
            (
                "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT",
                "http://collector:4317",
            ),
        ]));
        assert_eq!(localhost.len(), 1);
        assert!(localhost[0].contains("No endpoint is set for logs, so they go to localhost"));

        // Detailed beta tracing turns notice off
        assert!(
            otel_endpoint_notices(&env_of(&[
                ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
                ("OTEL_METRICS_EXPORTER", "otlp"),
                ("ENABLE_BETA_TRACING_DETAILED", "1"),
            ]))
            .is_empty()
        );
    }
}
