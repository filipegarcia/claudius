//! `AddServerForm` (page.tsx:364): its choices and checkboxes, and
//! `submit`'s validation and the `McpServerConfig` it builds, with the
//! TS's error texts.

use claudius_agent::js;
use claudius_core::js_string;
use serde_json::{Map, Value};

use crate::types::Scope;

/// The form's `Transport`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transport {
    Stdio,
    Http,
    Sse,
}

impl Transport {
    /// The `<select>`'s order.
    pub const ALL: [Transport; 3] = [Transport::Stdio, Transport::Http, Transport::Sse];

    pub fn as_str(self) -> &'static str {
        match self {
            Transport::Stdio => "stdio",
            Transport::Http => "http",
            Transport::Sse => "sse",
        }
    }
}

/// The form's text fields, as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Texts {
    pub name: String,
    pub command: String,
    pub args: String,
    pub url: String,
    pub headers: String,
    pub env: String,
}

/// The form's other state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddForm {
    pub scope: Scope,
    pub transport: Transport,
    pub always_load: bool,
    pub bare_elicitation: bool,
    pub submitting: bool,
    pub error: Option<String>,
    /// The scope and name [`Self::error`] last warned about.
    pub warned: Option<(Scope, String)>,
}

impl Default for AddForm {
    /// `useState<McpScope>("project")`, `useState<Transport>("stdio")`.
    fn default() -> Self {
        AddForm {
            scope: Scope::Project,
            transport: Transport::Stdio,
            always_load: false,
            bare_elicitation: false,
            submitting: false,
            error: None,
            warned: None,
        }
    }
}

/// What a valid form posts: `{scope, cwd, name, config}` without the cwd.
#[derive(Clone, Debug, PartialEq)]
pub struct Submission {
    pub scope: Scope,
    /// `name.trim()`.
    pub name: String,
    pub config: Value,
}

impl AddForm {
    /// `submit()`'s checks (page.tsx:397): the first that fails is the
    /// error the form shows; else what it posts.
    pub fn validate(&self, t: &Texts) -> Result<Submission, String> {
        let name = js::trim(&t.name);
        if name.is_empty() {
            return Err("Name required".into());
        }
        let mut config = Map::new();
        if self.transport == Transport::Stdio {
            let command = js::trim(&t.command);
            if command.is_empty() {
                return Err("Command required for stdio".into());
            }
            let env = parse_record(&t.env).map_err(|e| format!("env: {e}"))?;
            config.insert("type".into(), "stdio".into());
            config.insert("command".into(), command.into());
            let args = js::trim(&t.args);
            if !args.is_empty() {
                config.insert("args".into(), split_whitespace(args).into());
            }
            if !env.is_empty() {
                config.insert("env".into(), Value::Object(env));
            }
        } else {
            let url = js::trim(&t.url);
            if url.is_empty() {
                return Err("URL required".into());
            }
            let headers = parse_record(&t.headers).map_err(|e| format!("headers: {e}"))?;
            config.insert("type".into(), self.transport.as_str().into());
            config.insert("url".into(), url.into());
            if !headers.is_empty() {
                config.insert("headers".into(), Value::Object(headers));
            }
        }
        // `alwaysLoad || undefined`: only a checked box is written.
        if self.always_load {
            config.insert("alwaysLoad".into(), true.into());
        }
        if self.bare_elicitation {
            config.insert("bareElicitationCapability".into(), true.into());
        }
        Ok(Submission {
            scope: self.scope,
            name: name.to_owned(),
            config: Value::Object(config),
        })
    }
}

/// `parseRecord(text)` (page.tsx:383): blank is `{}`; else `JSON.parse`
/// (V8's `SyntaxError` message on failure), which must give a plain
/// object, each value through `String(v)`, in `Object.entries` order.
/// `out["__proto__"] = …` sets the prototype instead of a key, so that key
/// is dropped, as in the TS.
pub fn parse_record(text: &str) -> Result<Map<String, Value>, String> {
    if js::trim(text).is_empty() {
        return Ok(Map::new());
    }
    let obj = js_string::parse(text)?;
    let Value::Object(map) = obj else {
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

/// `s.split(/\s+/)` of a trimmed, non-empty `s`.
pub fn split_whitespace(s: &str) -> Vec<String> {
    s.split(js::is_whitespace)
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}
