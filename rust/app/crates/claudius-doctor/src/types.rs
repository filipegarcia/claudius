//! The Doctor page's data, as `app/doctor/page.tsx` types it (`Check`,
//! `Report`) and reads it: the report is `(await res.json()) as Report`,
//! unchecked, so every field is read off the JSON the way the page's JSX
//! reads it ([`Report::from_value`]). The wire is `app/api/doctor/route.ts`'s
//! (served here by `claudius-server`'s `doctor.rs` over
//! `claudius_core::doctor`, which builds it as JSON values: there is no
//! typed report in `claudius_core` to reuse).

use claudius_agent::js;
use serde_json::Value;

/// `Check.category` values (CC 2.1.283 / 2.1.327): the `/doctor prompt-audit`
/// and `/doctor` config-files checks, drawn in their own sections, which
/// `?section=prompt-audit` and `?section=config-files` scroll to.
pub const PROMPT_AUDIT: &str = "prompt-audit";
pub const CONFIG_FILES: &str = "config-files";

/// `Check.status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
    /// Anything else (the route never sends one): no icon, no tint.
    Other,
}

impl Status {
    fn of(v: Option<&Value>) -> Status {
        match v.and_then(Value::as_str) {
            Some("ok") => Status::Ok,
            Some("warn") => Status::Warn,
            Some("fail") => Status::Fail,
            _ => Status::Other,
        }
    }

    /// `c.status === "ok"`.
    pub fn is_ok(self) -> bool {
        self == Status::Ok
    }
}

/// `Check.link`: a navigation affordance (`<Link href>`), drawn as a
/// button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckLink {
    pub href: String,
    pub label: String,
}

/// One row (`Check`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub id: String,
    pub label: String,
    pub status: Status,
    /// `c.detail`, when truthy (an empty string draws no detail line).
    pub detail: Option<String>,
    /// `!!c.fixable`.
    pub fixable: bool,
    /// `c.link`, when truthy.
    pub link: Option<CheckLink>,
    /// `c.category`, when a string.
    pub category: Option<String>,
}

impl Check {
    /// `c.category === "prompt-audit"`.
    pub fn is_prompt_audit(&self) -> bool {
        self.category.as_deref() == Some(PROMPT_AUDIT)
    }

    /// `c.category === "config-files"`.
    pub fn is_config_files(&self) -> bool {
        self.category.as_deref() == Some(CONFIG_FILES)
    }

    /// `c.category === undefined` (general "Checks" section).
    pub fn is_general(&self) -> bool {
        self.category.is_none()
    }

    /// A check as the page reads one.
    pub fn from_value(v: &Value) -> Check {
        let get = |k: &str| v.get(k);
        Check {
            id: js::to_string(get("id")),
            label: shown(get("label")),
            status: Status::of(get("status")),
            detail: get("detail")
                .filter(|d| js::truthy(d))
                .map(|d| shown(Some(d))),
            fixable: get("fixable").is_some_and(js::truthy),
            link: get("link").filter(|l| js::truthy(l)).map(|l| CheckLink {
                href: js::to_string(l.get("href")),
                label: shown(l.get("label")),
            }),
            category: get("category").and_then(Value::as_str).map(str::to_owned),
        }
    }
}

/// `report.runtime`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Runtime {
    pub node: String,
    pub platform: String,
    pub arch: String,
}

/// The `GET /api/doctor` body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub runtime: Runtime,
    /// `report.sdk.version` (`null`: the package wasn't found).
    pub sdk_version: Option<String>,
    pub checks: Vec<Check>,
}

impl Report {
    /// The report as the page reads it. A body that isn't the report's
    /// shape throws in React's render (the page's error boundary); here
    /// its missing parts read as empty.
    pub fn from_value(v: &Value) -> Report {
        let runtime = v.get("runtime");
        let rt = |k: &str| shown(runtime.and_then(|r| r.get(k)));
        Report {
            runtime: Runtime {
                node: rt("node"),
                platform: rt("platform"),
                arch: rt("arch"),
            },
            sdk_version: v
                .get("sdk")
                .and_then(|s| s.get("version"))
                .filter(|x| !x.is_null())
                .map(|x| shown(Some(x))),
            checks: v
                .get("checks")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(Check::from_value).collect())
                .unwrap_or_default(),
        }
    }

    /// The "Agent SDK" stat: `report.sdk.version ?? "—"`.
    pub fn sdk_shown(&self) -> &str {
        self.sdk_version.as_deref().unwrap_or("\u{2014}")
    }
}

/// The `GET /api/doctor/connectivity` body (`ApiConnectivityReport`,
/// CC 2.1.331).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApiConnectivityReport {
    pub tested: bool,
    pub passed: bool,
    pub lines: Vec<String>,
    /// `report.hint`, when truthy.
    pub hint: Option<String>,
}

impl ApiConnectivityReport {
    /// Reads an `ApiConnectivityReport` from JSON defensively (missing or
    /// unexpected fields degrade cleanly to defaults).
    pub fn from_value(v: &Value) -> ApiConnectivityReport {
        let get = |k: &str| v.get(k);
        ApiConnectivityReport {
            tested: get("tested").is_some_and(js::truthy),
            passed: get("passed").is_some_and(js::truthy),
            lines: get("lines")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| shown(Some(x))).collect())
                .unwrap_or_default(),
            hint: get("hint")
                .filter(|h| js::truthy(h))
                .map(|h| shown(Some(h))),
        }
    }
}

/// Visual state of the API connectivity section (`app/doctor/page.tsx:251`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectivityState {
    Testing,
    Error,
    Skipped,
    Ok,
    Fail,
}

impl ConnectivityState {
    /// The `data-state` attribute value (`testing`, `error`, `skipped`, `ok`, `fail`).
    pub fn as_str(self) -> &'static str {
        match self {
            ConnectivityState::Testing => "testing",
            ConnectivityState::Error => "error",
            ConnectivityState::Skipped => "skipped",
            ConnectivityState::Ok => "ok",
            ConnectivityState::Fail => "fail",
        }
    }
}

/// A JSX child's text: a string as is, a number as `String(n)`, anything
/// else (a boolean, `null`, missing) nothing.
pub fn shown(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(n @ Value::Number(_)) => js::to_string(Some(n)),
        _ => String::new(),
    }
}
