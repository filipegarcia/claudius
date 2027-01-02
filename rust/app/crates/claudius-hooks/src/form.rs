//! `AddHookForm` (page.tsx:381): its choices and toggles, `submit()`'s
//! checks and the `HookGroup` it builds (page.tsx:444-518), with the TS's
//! error texts, and the browser's own check of the `type="number" min={0}`
//! timeout field that runs before `onSubmit` does.

use claudius_agent::js;
use claudius_core::{hooks, js_string};
use serde_json::{Map, Value};

use crate::types::{self, HandlerType, HookOnFailure, OnFailureIgnored};

/// `useState<"POST" | "GET">("POST")`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Method {
    #[default]
    Post,
    Get,
}

impl Method {
    /// The select's order (page.tsx:620).
    pub const ALL: [Method; 2] = [Method::Post, Method::Get];

    pub fn as_str(self) -> &'static str {
        match self {
            Method::Post => "POST",
            Method::Get => "GET",
        }
    }
}

/// The form's four `<select>`s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Select {
    Event,
    Type,
    Method,
    /// `mcp_tool`'s "On failure" (page.tsx:857-866, CC 2.1.353).
    McpOnFailure,
}

impl Select {
    pub fn id(self) -> &'static str {
        match self {
            Select::Event => "event",
            Select::Type => "type",
            Select::Method => "method",
            Select::McpOnFailure => "mcp-onfailure",
        }
    }

    /// The trigger's test selector: `hook-form-<id>`, or the TS's own
    /// `data-testid` where it has one (`hook-mcp-onfailure-select`).
    pub fn trigger(self) -> String {
        match self {
            Select::McpOnFailure => "hook-mcp-onfailure-select".into(),
            s => format!("hook-form-{}", s.id()),
        }
    }
}

/// The "On failure" select's options (page.tsx:863-865): `value` (the
/// option's selector key, `default` for the empty one), what it sets, and
/// its text.
pub const MCP_ON_FAILURE_OPTIONS: [(&str, Option<HookOnFailure>, &str); 3] = [
    ("default", None, "default (unset)"),
    (
        "continue",
        Some(HookOnFailure::Continue),
        "continue \u{2014} let the action go ahead",
    ),
    (
        "block",
        Some(HookOnFailure::Block),
        "block \u{2014} stop the action",
    ),
];

/// `hook-mcp-onfailure-default-note` (page.tsx:873-877, CC 2.1.354): its
/// text and code pieces, `(text, is_code)`.
pub const MCP_DEFAULT_NOTE: [(&str, bool); 3] = [
    (
        "Left unset, Claude Code retries the call when this server restarts or its connection drops, so the hook may run twice, then lets the action go ahead. Choose ",
        false,
    ),
    ("block", true),
    (" to stop the action if the retry fails.", false),
];

/// The "On failure" select's tooltip (page.tsx:861).
pub const MCP_ON_FAILURE_TITLE: &str = "What happens when the call fails: the server isn't connected or signed in, or the call times out, errors or answers with invalid JSON.";

/// The form's toggles (`ToggleField`s).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Toggle {
    Async,
    AsyncRewake,
    Once,
    BlockOnFailure,
    ContinueOnBlock,
}

impl Toggle {
    /// The label (page.tsx:708-716, :756).
    pub fn label(self) -> &'static str {
        match self {
            Toggle::Async => "async",
            Toggle::AsyncRewake => "asyncRewake",
            Toggle::Once => "once",
            Toggle::BlockOnFailure => "onFailure: block",
            Toggle::ContinueOnBlock => "continueOnBlock",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Toggle::Async => "async",
            Toggle::AsyncRewake => "async-rewake",
            Toggle::Once => "once",
            Toggle::BlockOnFailure => "onfailure-block",
            Toggle::ContinueOnBlock => "continue-on-block",
        }
    }
}

/// The `onFailure: block` toggle's tooltip (command/http only since CC
/// 2.1.353, page.tsx:810).
pub const BLOCK_ON_FAILURE_TITLE: &str = "If the hook can't start, times out, or exits with an unexpected code, block the action instead of letting it through. Needs Claude Code 2.1.295 or later; older engines ignore it.";

/// The form's text fields, as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Texts {
    pub matcher: String,
    pub command: String,
    pub url: String,
    pub headers: String,
    pub prompt: String,
    pub model: String,
    pub server: String,
    pub tool: String,
    pub input: String,
    pub timeout: String,
    pub if_rule: String,
}

/// The form's other state (page.tsx:390-417).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddForm {
    pub event: &'static str,
    pub handler: HandlerType,
    pub method: Method,
    pub async_: bool,
    pub async_rewake: bool,
    pub once: bool,
    /// The command / http `onFailure: block` toggle (`blockOnFailure`).
    pub block_on_failure: bool,
    /// The `mcp_tool` "On failure" select (`mcpOnFailure`, CC 2.1.353):
    /// `None` is `""`, unset. Its own state: the toggle above isn't it.
    pub mcp_on_failure: Option<HookOnFailure>,
    pub continue_on_block: bool,
    pub error: Option<String>,
    pub submitting: bool,
    /// The browser's validation bubble on the timeout field (the form
    /// wasn't submitted).
    pub validity: Option<String>,
    /// The open select's list.
    pub open_select: Option<Select>,
    /// Which mount this is.
    pub generation: u64,
}

impl AddForm {
    /// `useState("PostToolUse")`, `useState("command")`, the rest off.
    pub fn new(generation: u64) -> AddForm {
        AddForm {
            event: "PostToolUse",
            handler: HandlerType::Command,
            method: Method::Post,
            async_: false,
            async_rewake: false,
            once: false,
            block_on_failure: false,
            mcp_on_failure: None,
            continue_on_block: false,
            error: None,
            submitting: false,
            validity: None,
            open_select: None,
            generation,
        }
    }

    /// The Event select's `onChange` (page.tsx:590): a `prompt` or `agent`
    /// handler falls back to `command` on an event that won't run it.
    pub fn set_event(&mut self, event: &'static str) {
        self.event = event;
        if !types::handler_type_allowed(self.handler, event) {
            self.handler = HandlerType::Command;
        }
        self.open_select = None;
    }

    pub fn set_handler(&mut self, t: HandlerType) {
        self.handler = t;
        self.open_select = None;
    }

    pub fn set_method(&mut self, m: Method) {
        self.method = m;
        self.open_select = None;
    }

    /// The "On failure" select's `onChange` (page.tsx:859).
    pub fn set_mcp_on_failure(&mut self, v: Option<HookOnFailure>) {
        self.mcp_on_failure = v;
        self.open_select = None;
    }

    /// `effectiveOnFailure` (page.tsx:462): the select's value for
    /// `mcp_tool`, else `block` while the toggle is on.
    pub fn effective_on_failure(&self) -> Option<HookOnFailure> {
        if self.handler == HandlerType::McpTool {
            self.mcp_on_failure
        } else {
            self.block_on_failure.then_some(HookOnFailure::Block)
        }
    }

    /// `hook-mcp-onfailure-default-note` shows (page.tsx:872): an
    /// `mcp_tool` hook with "On failure" unset.
    pub fn shows_mcp_default_note(&self) -> bool {
        self.handler == HandlerType::McpTool && self.mcp_on_failure.is_none()
    }

    /// The `block` note (or the ignored-event hint) under the `mcp_tool`
    /// row shows (page.tsx:879): "On failure" is `block`.
    pub fn shows_mcp_block_note(&self) -> bool {
        self.handler == HandlerType::McpTool && self.mcp_on_failure == Some(HookOnFailure::Block)
    }

    /// Opens a select's list, or closes it when it is the open one.
    pub fn toggle_select(&mut self, s: Select) {
        self.open_select = if self.open_select == Some(s) {
            None
        } else {
            Some(s)
        };
    }

    pub fn toggle(&mut self, t: Toggle) {
        let v = match t {
            Toggle::Async => &mut self.async_,
            Toggle::AsyncRewake => &mut self.async_rewake,
            Toggle::Once => &mut self.once,
            Toggle::BlockOnFailure => &mut self.block_on_failure,
            Toggle::ContinueOnBlock => &mut self.continue_on_block,
        };
        *v = !*v;
    }

    pub fn is_on(&self, t: Toggle) -> bool {
        match t {
            Toggle::Async => self.async_,
            Toggle::AsyncRewake => self.async_rewake,
            Toggle::Once => self.once,
            Toggle::BlockOnFailure => self.block_on_failure,
            Toggle::ContinueOnBlock => self.continue_on_block,
        }
    }

    /// `onFailureIgnored` (page.tsx:464): the hint under the toggles, off
    /// [`AddForm::effective_on_failure`].
    pub fn on_failure_ignored(&self) -> Option<OnFailureIgnored> {
        types::on_failure_block_ignored_reason(
            self.handler.as_str(),
            Some(self.event),
            self.effective_on_failure() == Some(HookOnFailure::Block),
            self.async_,
            self.async_rewake,
        )
    }

    /// Whether the `command` / `http` row (timeout and four toggles) shows
    /// (page.tsx:764).
    pub fn shows_on_failure_row(&self) -> bool {
        matches!(self.handler, HandlerType::Command | HandlerType::Http)
    }

    /// Whether a timeout field is on the form (every handler type takes one,
    /// page.tsx:769, :812).
    pub fn shows_timeout(&self) -> bool {
        true
    }

    /// The timeout field's placeholder (page.tsx:704, :749).
    pub fn timeout_placeholder(&self) -> &'static str {
        if self.handler == HandlerType::Agent {
            "60 (default)"
        } else {
            "(default)"
        }
    }

    /// The Matcher field's placeholder (page.tsx:564): the event's hint.
    pub fn matcher_placeholder(&self) -> &'static str {
        types::event_spec(self.event)
            .and_then(|s| s.matcher_hint)
            .unwrap_or("(any)")
    }

    /// `submit()` (page.tsx:444), after the browser's check of the timeout
    /// field: the event and the group it posts, or what stops it.
    pub fn validate(&self, t: &Texts) -> Result<(&'static str, Value), Stop> {
        let timeout = if self.shows_timeout() {
            timeout_value(&t.timeout).map_err(Stop::Validity)?
        } else {
            // `mcp_tool` never reads it.
            None
        };
        // A field the event doesn't show isn't sent.
        let if_rule = if hooks::if_allowed(self.event) {
            js::trim(&t.if_rule)
        } else {
            ""
        };
        let matcher = if hooks::matcher_allowed(self.event) {
            t.matcher.as_str()
        } else {
            ""
        };
        if let Some(server) = hooks::server_only_matcher(self.event, matcher) {
            return Err(Stop::Error(format!(
                "the matcher {server} matches no tool \u{2014} for every tool of that server, write {server}__.*"
            )));
        }
        let mut h = Map::new();
        let put = |h: &mut Map<String, Value>, k: &str, v: Value| {
            h.insert(k.to_owned(), v);
        };
        h.insert("type".into(), self.handler.as_str().into());
        match self.handler {
            HandlerType::Command => {
                let command = js::trim(&t.command);
                if command.is_empty() {
                    return Err(Stop::Error("command required".into()));
                }
                put(&mut h, "command", command.into());
                self.background(&mut h, timeout);
            }
            HandlerType::Http => {
                let url = js::trim(&t.url);
                if url.is_empty() {
                    return Err(Stop::Error("url required".into()));
                }
                let headers =
                    parse_record(&t.headers).map_err(|e| Stop::Error(format!("headers: {e}")))?;
                put(&mut h, "url", url.into());
                put(&mut h, "method", self.method.as_str().into());
                if !headers.is_empty() {
                    put(&mut h, "headers", Value::Object(headers));
                }
                self.background(&mut h, timeout);
            }
            HandlerType::Prompt | HandlerType::Agent => {
                if js::trim(&t.prompt).is_empty() {
                    return Err(Stop::Error("prompt required".into()));
                }
                if self.handler == HandlerType::Prompt && !types::prompt_handler_allowed(self.event)
                {
                    return Err(Stop::Error(format!(
                        "prompt hooks don't run on {} \u{2014} use command or http",
                        self.event
                    )));
                }
                if self.handler == HandlerType::Agent && !types::agent_handler_allowed(self.event) {
                    return Err(Stop::Error(format!(
                        "agent hooks don't run on {} \u{2014} use command or http",
                        self.event
                    )));
                }
                // The prompt as typed (only checked trimmed).
                put(&mut h, "prompt", t.prompt.clone().into());
                let model = js::trim(&t.model);
                if !model.is_empty() {
                    put(&mut h, "model", model.into());
                }
                if let Some(n) = timeout {
                    put(&mut h, "timeout", number(n));
                }
                if self.handler == HandlerType::Prompt && self.continue_on_block {
                    put(&mut h, "continueOnBlock", true.into());
                }
                if self.once {
                    put(&mut h, "once", true.into());
                }
            }
            HandlerType::McpTool => {
                let server = js::trim(&t.server);
                if server.is_empty() {
                    return Err(Stop::Error("server required".into()));
                }
                let tool = js::trim(&t.tool);
                if tool.is_empty() {
                    return Err(Stop::Error("tool required".into()));
                }
                if tool.starts_with("mcp__") {
                    return Err(Stop::Error(
                        "tool is the tool's own name on the server (e.g. notify), not mcp__server__tool"
                            .into(),
                    ));
                }
                let input = parse_args(&t.input).map_err(|e| Stop::Error(format!("input: {e}")))?;
                put(&mut h, "server", server.into());
                put(&mut h, "tool", tool.into());
                if !input.is_empty() {
                    put(&mut h, "input", Value::Object(input));
                }
                if let Some(n) = timeout {
                    put(&mut h, "timeout", number(n));
                }
                if self.once {
                    put(&mut h, "once", true.into());
                }
                // `...(mcpOnFailure ? { onFailure: mcpOnFailure } : {})`.
                if let Some(o) = self.mcp_on_failure {
                    put(&mut h, "onFailure", o.as_str().into());
                }
            }
        }
        if !if_rule.is_empty() {
            put(&mut h, "if", if_rule.into());
        }
        let h = Value::Object(h);
        // What the server refuses, said in the form.
        if let Some(why) = claudius_core::settings_check::hook_problem(&h) {
            return Err(Stop::Error(format!("this hook {why}")));
        }
        let mut group = Map::new();
        // The matcher as typed, when not empty.
        if !matcher.is_empty() {
            group.insert("matcher".into(), matcher.into());
        }
        group.insert("hooks".into(), Value::Array(vec![h]));
        Ok((self.event, Value::Object(group)))
    }

    /// A command / http handler's `timeout`, `async`, `asyncRewake`,
    /// `once` and `onFailure`, in the TS's spread order.
    fn background(&self, h: &mut Map<String, Value>, timeout: Option<f64>) {
        if let Some(n) = timeout {
            h.insert("timeout".into(), number(n));
        }
        if self.async_ {
            h.insert("async".into(), true.into());
        }
        if self.async_rewake {
            h.insert("asyncRewake".into(), true.into());
        }
        if self.once {
            h.insert("once".into(), true.into());
        }
        if self.block_on_failure {
            h.insert("onFailure".into(), "block".into());
        }
    }
}

/// What stops a submit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The browser's constraint check on the timeout field: the bubble's
    /// text; `onSubmit` never runs (the form's error stays as it was).
    Validity(String),
    /// `setError(…)`.
    Error(String),
}

/// A JSON number (the timeout is finite: [`timeout_value`] refuses the
/// rest), an integer when it is one (`JSON.stringify` prints it so either
/// way; `-0` prints `0`).
fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_992.0 {
        return Value::from(n as i64);
    }
    serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
}

/// The HTML "valid floating-point number": `-`?, then digits, digits `.`
/// digits, or `.` digits, then an optional `e`/`E`, sign and digits.
pub fn is_valid_float(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i > start
    };
    if b.first() == Some(&b'-') {
        i += 1;
    }
    let int = digits(&mut i);
    if i < b.len() && b[i] == b'.' {
        i += 1;
        if !digits(&mut i) {
            return false;
        }
    } else if !int {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
            i += 1;
        }
        if !digits(&mut i) {
            return false;
        }
    }
    i == b.len()
}

/// The timeout field (`type="number" min={0}`, step 1) as the browser
/// reads it at submit: empty is no timeout; text that isn't a finite
/// number is `badInput`; below 0 is `rangeUnderflow`; a fraction is
/// `stepMismatch`. The `Err`s are Chromium's bubble texts.
pub fn timeout_value(text: &str) -> Result<Option<f64>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    let n = if is_valid_float(text) {
        text.parse::<f64>().ok().filter(|n| n.is_finite())
    } else {
        None
    };
    let Some(n) = n else {
        return Err("Please enter a number.".into());
    };
    if n < 0.0 {
        return Err("Value must be greater than or equal to 0.".into());
    }
    if n.fract() != 0.0 {
        let (lo, hi) = (n.floor(), n.floor() + 1.0);
        return Err(format!(
            "Please enter a valid value. The two nearest valid values are {} and {}.",
            js::number_to_string(lo),
            js::number_to_string(hi)
        ));
    }
    // `Number(e.target.value)`: `-0` stays as typed, `JSON.stringify` writes 0.
    Ok(Some(n))
}

/// `parseRecord(text)` (page.tsx:419): blank is `{}`; else `JSON.parse`
/// (V8's `SyntaxError` message on failure), which must give a plain
/// object, each value through `String(v)`, in `Object.entries` order.
/// `out["__proto__"] = "…"` is a no-op (a string isn't a prototype), so
/// that key is dropped.
pub fn parse_record(text: &str) -> Result<Map<String, Value>, String> {
    if js::trim(text).is_empty() {
        return Ok(Map::new());
    }
    let Value::Object(map) = js_string::parse(text)? else {
        return Err("must be a JSON object".into());
    };
    let mut out = Map::new();
    for (k, v) in js::own_keys_order(&map) {
        if k == "__proto__" {
            continue;
        }
        out.insert(k.clone(), Value::String(js::to_string(Some(v))));
    }
    Ok(out)
}

/// `parseArgs(text)` (page.tsx:432): blank is `{}`; else the parsed plain
/// object as is (`JSON.parse` keeps a `__proto__` key as data).
pub fn parse_args(text: &str) -> Result<Map<String, Value>, String> {
    if js::trim(text).is_empty() {
        return Ok(Map::new());
    }
    match js_string::parse(text)? {
        Value::Object(map) => Ok(map),
        _ => Err("must be a JSON object".into()),
    }
}
