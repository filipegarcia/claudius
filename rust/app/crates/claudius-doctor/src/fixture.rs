//! [`FixtureDoctorData`]: the Doctor page's requests answered from memory,
//! for the app over its fixture, the tests and the screenshots. Each answer
//! is settable (a value, an error, or never answering, for the loading and
//! in-flight states), and every call is logged. By default a Fix works as
//! the route's does: the check turns ok on the next run.

use std::sync::{Arc, Mutex};

use futures::future::{BoxFuture, FutureExt as _};
use serde_json::{Value, json};

use crate::data::{DoctorData, DoctorFuture};
use crate::types::{ApiConnectivityReport, Report};

/// A request the page made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    Report,
    Connectivity,
    Fix(String),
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

struct Inner {
    /// The report as JSON (what `GET /api/doctor` answers), or the error.
    report: Answer<Result<Value, String>>,
    /// The connectivity report as JSON (`GET /api/doctor/connectivity`).
    connectivity: Answer<Result<Value, String>>,
    /// `None`: a fix works and turns its check ok.
    fix: Option<Answer<Result<(), String>>>,
    calls: Vec<Call>,
}

/// The page's data from memory (cheap to clone: the clones share it).
#[derive(Clone)]
pub struct FixtureDoctorData {
    inner: Arc<Mutex<Inner>>,
}

/// The demo's workspace (the shell fixture's first).
pub const DEMO_WS: &str = "wks_3f2a9c81d0e4";

fn check(id: &str, label: &str, status: &str, detail: &str) -> Value {
    json!({"id": id, "label": label, "status": status, "detail": detail})
}

/// The environment checks of a healthy machine, in the route's order.
fn environment() -> Vec<Value> {
    vec![
        check("node", "Node.js", "ok", "v22.12.0"),
        check(
            "agent-sdk",
            "@anthropic-ai/claude-agent-sdk",
            "ok",
            "0.3.299 (Claude Code 2.1.299)",
        ),
        check("auth", "Auth", "ok", "OAuth credentials file present"),
        json!({"id": "claude-dir", "label": "~/.claude", "status": "ok",
               "detail": "/Users/demo/.claude", "fixable": false}),
        json!({"id": "projects-dir", "label": "~/.claude/projects", "status": "ok",
               "detail": "writable", "fixable": false}),
        check("git", "git", "ok", "git version 2.47.1"),
    ]
}

fn report_of(checks: Vec<Value>, sdk: Value) -> Value {
    json!({
        "runtime": {"node": "22.12.0", "platform": "darwin", "arch": "arm64"},
        "sdk": {"version": sdk},
        "checks": checks,
    })
}

/// A reachable API connectivity report (`GET /api/doctor/connectivity`, CC 2.1.331).
pub fn api_connectivity_ok() -> Value {
    json!({
        "tested": true,
        "passed": true,
        "lines": [
            "Reachable: HTTP 200 in 84 ms",
            "API URL: https://api.anthropic.com (default)",
        ],
    })
}

/// A failed API connectivity report with TLS hint (`GET /api/doctor/connectivity`).
pub fn api_connectivity_failed() -> Value {
    json!({
        "tested": true,
        "passed": false,
        "lines": [
            "Unreachable: UNABLE_TO_VERIFY_LEAF_SIGNATURE",
            "API URL: https://api.anthropic.com (default)",
        ],
        "hint": "Check your proxy, firewall, or VPN settings, or set NODE_EXTRA_CA_CERTS.",
    })
}

/// A skipped API connectivity report (`GET /api/doctor/connectivity`).
pub fn api_connectivity_skipped() -> Value {
    json!({
        "tested": false,
        "passed": false,
        "lines": [
            "Skipped: CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC is set",
        ],
    })
}

/// Clean `config-files` rows (`app/api/doctor/route.ts` / `configFileChecks`).
fn clean_config_files() -> Vec<Value> {
    vec![
        json!({
            "id": "config-files:agents-skills",
            "label": "Agent and skill files",
            "status": "ok",
            "detail": "No broken frontmatter found",
            "category": "config-files",
        }),
        json!({
            "id": "config-files:keybindings",
            "label": "Keybindings",
            "status": "ok",
            "detail": "No errors found",
            "category": "config-files",
        }),
    ]
}

/// Every check ok, clean config files, one clean prompt audit.
pub fn all_green() -> Value {
    let mut checks = environment();
    checks.extend(clean_config_files());
    checks.push(json!({
        "id": format!("prompt-audit:{DEMO_WS}"),
        "label": "Prompt audit \u{2014} claudius",
        "status": "ok",
        "detail": "No broken references, contradicting instructions, or stale prompting patterns found.",
        "category": "prompt-audit",
    }));
    report_of(checks, json!("0.3.299"))
}

/// Warnings: no credentials, `~/.claude/projects` missing (fixable), a
/// large CLAUDE.md, ignored telemetry env, clean config files, and a prompt
/// audit with findings.
pub fn warnings() -> Value {
    let mut checks = environment();
    checks[2] = check(
        "auth",
        "Auth",
        "warn",
        "No API key or OAuth credentials found",
    );
    checks[4] = json!({"id": "projects-dir", "label": "~/.claude/projects", "status": "warn",
        "detail": "missing or read-only \u{2014} sessions can't persist", "fixable": true});
    checks.push(json!({
        "id": format!("claude-md-size:{DEMO_WS}"),
        "label": "CLAUDE.md size \u{2014} claudius",
        "status": "warn",
        "detail": "412 lines (~23 KB) across 3 instruction files (CLAUDE.md scopes incl. @-imports and .claude/rules) \u{2014} Claude can usually re-derive routine info (file layout, tech stack, build commands) from the codebase itself; consider trimming content it doesn't need spelled out, or moving procedures into a skill.",
        "link": {"href": format!("/{DEMO_WS}/memory"), "label": "Review in Memory"},
    }));
    checks.extend(clean_config_files());
    checks.push(json!({
        "id": format!("prompt-audit:{DEMO_WS}"),
        "label": "Prompt audit \u{2014} claudius",
        "status": "warn",
        "detail": "1 path reference to a missing file \u{b7} 2 stale prompting patterns. claude-md:project \u{2014} references missing `lib/server/does-not-exist.ts`; claude-md:project \u{2014} chain-of-thought scaffolding \u{2014} redundant with native extended thinking (\"Always think step by step before writing code.\"); skill:my-skill \u{2014} pre-Claude assistant-persona boilerplate (\"You are a helpful AI assistant.\")",
        "link": {"href": format!("/{DEMO_WS}/memory"), "label": "Review in Memory"},
        "category": "prompt-audit",
    }));
    checks.push(json!({
        "id": "prompt-audit:wks_8b1d55e07a29",
        "label": "Prompt audit \u{2014} website",
        "status": "ok",
        "detail": "No broken references, contradicting instructions, or stale prompting patterns found.",
        "category": "prompt-audit",
    }));
    checks.push(json!({
        "id": format!("telemetry-env:{DEMO_WS}"),
        "label": "Ignored telemetry env \u{2014} claudius",
        "status": "warn",
        "detail": "1 telemetry env var (OTEL_EXPORTER_OTLP_ENDPOINT) set in this workspace's project/local settings are IGNORED \u{2014} Claude Code only honors telemetry export/content vars from user or managed settings. Move them to your user-scope env for them to take effect.",
        "link": {"href": "/settings", "label": "Open Settings \u{2192} Environment"},
    }));
    report_of(checks, json!("0.3.299"))
}

/// Parity scenarios (CC 2.1.327, 2.1.328, 2.1.352): broken agent/skill/keybindings
/// files, OpenTelemetry exporter with no endpoint, `fseventsd` memory warning,
/// slow shell start warning, and unexpanded `~` `CLAUDE_CONFIG_DIR`.
pub fn parity_warnings() -> Value {
    let mut checks = environment();
    // As `/api/doctor` words them (claudius-core's `doctor.rs` and
    // `doctor_macos.rs`).
    checks.push(check(
        "config-dir-tilde",
        "CLAUDE_CONFIG_DIR",
        "warn",
        "~/.claude-custom starts with ~, which isn't expanded, so each project gets its own config folder. Set it to a full path (e.g. /Users/demo/.claude-custom) and restart Claudius.",
    ));
    checks.push(check(
        "fseventsd-memory",
        "macOS file watching (fseventsd)",
        "warn",
        "Memory used by macOS's file-watching service (fseventsd): 1.8 GB. Restart this Mac, or run sudo killall fseventsd to restart only that service, then restart Claudius so it and its sessions pick up file changes again.",
    ));
    checks.push(check(
        "shell-start",
        "Shell start",
        "warn",
        "Shell start, without startup files: 380 ms (fastest of 3, zsh -f -c exit). That normally takes under 150 ms; slow starts delay the commands and hooks Claude Code runs. A common cause is security software that scans every new process \u{2014} if it stays slow when the machine is idle, show this to your IT team.",
    ));
    checks.push(json!({
        "id": "config-file:agent:user:broken-agent",
        "label": "Broken agent \u{2014} broken-agent.md",
        "status": "warn",
        "detail": "YAML parse error at line 2: bad indentation",
        "link": {"href": format!("/{DEMO_WS}/agents"), "label": "Open Agents"},
        "category": "config-files",
    }));
    checks.push(json!({
        "id": "config-file:skill:project:broken-skill",
        "label": "Broken skill \u{2014} broken-skill/SKILL.md",
        "status": "warn",
        "detail": "YAML parse error at line 3: unexpected end of stream",
        "link": {"href": format!("/{DEMO_WS}/skills"), "label": "Open Skills"},
        "category": "config-files",
    }));
    checks.push(json!({
        "id": "config-file:keybindings",
        "label": "Keybindings",
        "status": "warn",
        "detail": "Invalid JSON in ~/.claude/keybindings.json",
        "link": {"href": format!("/{DEMO_WS}/keybindings"), "label": "Open Keybindings"},
        "category": "config-files",
    }));
    checks.push(json!({
        "id": "config-file:telemetry:otel-endpoint",
        "label": "OpenTelemetry exporter has no endpoint",
        "status": "warn",
        "detail": "OTEL_METRICS_EXPORTER is set to otlp without OTEL_EXPORTER_OTLP_ENDPOINT \u{2014} telemetry data will be dropped.",
        "link": {"href": "/settings", "label": "Open Settings \u{2192} Environment"},
        "category": "config-files",
    }));
    report_of(checks, json!("0.3.352"))
}

/// Failures: an old Node, no SDK package, `~/.claude` missing (both
/// directory checks fixable), git missing, prompt caching off, and no
/// prompt-audit sources.
pub fn failures() -> Value {
    let checks = vec![
        check("node", "Node.js", "fail", "v16.20.2"),
        check(
            "agent-sdk",
            "@anthropic-ai/claude-agent-sdk",
            "fail",
            "package not found \u{2014} npm install",
        ),
        check(
            "auth",
            "Auth",
            "warn",
            "No API key or OAuth credentials found",
        ),
        json!({"id": "claude-dir", "label": "~/.claude", "status": "warn",
               "detail": "/Users/demo/.claude", "fixable": true}),
        json!({"id": "projects-dir", "label": "~/.claude/projects", "status": "warn",
               "detail": "missing or read-only \u{2014} sessions can't persist", "fixable": true}),
        check(
            "git",
            "git",
            "warn",
            "git not on PATH \u{2014} worktrees won't work",
        ),
        check(
            "prompt-caching",
            "Prompt caching",
            "warn",
            "DISABLE_PROMPT_CACHING is set \u{2014} caching off increases token cost and latency",
        ),
    ];
    let mut r = report_of(checks, Value::Null);
    r["runtime"]["node"] = json!("16.20.2");
    r
}

/// What a fix does to the report: the check turns ok, no longer fixable,
/// with the detail the route gives a healthy one.
fn fixed(report: &mut Value, id: &str) {
    let Some(checks) = report.get_mut("checks").and_then(Value::as_array_mut) else {
        return;
    };
    for c in checks.iter_mut().filter(|c| c["id"] == id) {
        c["status"] = json!("ok");
        c["fixable"] = json!(false);
        if id == "projects-dir" {
            c["detail"] = json!("writable");
        }
    }
}

impl FixtureDoctorData {
    /// Answers `report` (JSON, as the route's body) and fixes as the route.
    pub fn new(report: Value) -> Self {
        FixtureDoctorData {
            inner: Arc::new(Mutex::new(Inner {
                report: Answer::Ready(Ok(report)),
                connectivity: Answer::Ready(Ok(api_connectivity_ok())),
                fix: None,
                calls: Vec::new(),
            })),
        }
    }

    /// The demo: [`warnings`].
    pub fn demo() -> Self {
        Self::new(warnings())
    }

    /// The next runs answer `answer` (the body, or the error text).
    pub fn set_report(&self, answer: Answer<Result<Value, String>>) {
        self.inner.lock().unwrap().report = answer;
    }

    /// The next connectivity runs answer `answer` (the body, or the error text).
    pub fn set_connectivity(&self, answer: Answer<Result<Value, String>>) {
        self.inner.lock().unwrap().connectivity = answer;
    }

    /// The next fixes answer `answer` (`None`: they work).
    pub fn set_fix(&self, answer: Option<Answer<Result<(), String>>>) {
        self.inner.lock().unwrap().fix = answer;
    }

    /// Every call so far, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.inner.lock().unwrap().calls.clone()
    }

    /// How many calls match.
    pub fn count(&self, f: impl Fn(&Call) -> bool) -> usize {
        self.inner
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| f(c))
            .count()
    }
}

impl DoctorData for FixtureDoctorData {
    fn report(&self) -> DoctorFuture<Option<Report>> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.push(Call::Report);
        let fut = inner.report.future();
        async move {
            fut.await
                .map(|v| claudius_agent::js::truthy(&v).then(|| Report::from_value(&v)))
        }
        .boxed()
    }

    fn connectivity(&self) -> DoctorFuture<Option<ApiConnectivityReport>> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.push(Call::Connectivity);
        let fut = inner.connectivity.future();
        async move {
            fut.await.map(|v| {
                claudius_agent::js::truthy(&v).then(|| ApiConnectivityReport::from_value(&v))
            })
        }
        .boxed()
    }

    fn fix(&self, id: &str) -> DoctorFuture<()> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.push(Call::Fix(id.to_owned()));
        if let Some(answer) = &inner.fix {
            return answer.future();
        }
        if !matches!(id, "claude-dir" | "projects-dir") {
            return futures::future::ready(Err("Unknown or non-fixable check id".to_owned()))
                .boxed();
        }
        // `mkdir -p` of that one directory: `~/.claude` made leaves
        // `~/.claude/projects` missing still.
        if let Answer::Ready(Ok(report)) = &mut inner.report {
            fixed(report, id);
        }
        futures::future::ready(Ok(())).boxed()
    }
}
