//! The JSON the workspace dialogs read, and the small shared rules: the
//! icon palette, `letterFallback`, the directory listing and its macOS TCC
//! sentinel (`lib/shared/tcc-protected.ts`), the breadcrumbs.

use claudius_core::js_string;
use serde_json::{Map, Value, json};

/// `PRESET_COLORS` (WorkspaceForm.tsx:10, WorkspaceContextMenu.tsx:13).
pub const PRESET_COLORS: [&str; 8] = [
    "#d97757", "#5588dd", "#9d6cdd", "#2e9d8f", "#dd8e44", "#cc5577", "#33aabb", "#7d8a4c",
];

/// A workspace as the dialogs read it (`workspaces-store.ts` `Workspace`).
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceInfo {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub icon: Icon,
    /// `defaults`, as stored (`None` when absent).
    pub defaults: Option<Map<String, Value>>,
}

impl WorkspaceInfo {
    /// Reads a store entry (`GET /api/workspaces` row, `POST` answer).
    pub fn from_json(v: &Value) -> Option<WorkspaceInfo> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        Some(WorkspaceInfo {
            id: s("id")?,
            name: s("name").unwrap_or_default(),
            root_path: s("rootPath").unwrap_or_default(),
            icon: Icon::from_json(v.get("icon").unwrap_or(&Value::Null)),
            defaults: v.get("defaults").and_then(Value::as_object).cloned(),
        })
    }
}

/// `Icon`: `{kind: "letter", letter, color}` or `{kind: "image", ext}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Icon {
    Letter {
        letter: String,
        color: String,
    },
    Image {
        ext: String,
    },
    /// A kind this version doesn't know, as stored. A save leaves it out, as
    /// the TS does, so the stored one stays.
    Other(Value),
}

impl Icon {
    pub fn from_json(v: &Value) -> Icon {
        let f = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        match v.get("kind").and_then(Value::as_str) {
            Some("image") => Icon::Image { ext: f("ext") },
            Some("letter") => Icon::Letter {
                letter: f("letter"),
                color: f("color"),
            },
            _ => Icon::Other(v.clone()),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Icon::Letter { letter, color } => {
                json!({"kind": "letter", "letter": letter, "color": color})
            }
            Icon::Image { ext } => json!({"kind": "image", "ext": ext}),
            Icon::Other(v) => v.clone(),
        }
    }

    pub fn is_letter(&self) -> bool {
        matches!(self, Icon::Letter { .. })
    }

    pub fn is_image(&self) -> bool {
        matches!(self, Icon::Image { .. })
    }

    /// The letter icon's color, `None` for an image.
    pub fn color(&self) -> Option<&str> {
        match self {
            Icon::Letter { color, .. } => Some(color),
            Icon::Image { .. } | Icon::Other(_) => None,
        }
    }
}

/// `text` as a one-line field holds it: half an emoji shows as U+FFFD, and
/// line breaks go. Compared with anything else, such a field would be set
/// again at every draw, and each time ask for the next one.
pub fn shown_in_field(text: &str) -> String {
    claudius_core::js_string::lossy(text).replace(['\n', '\r'], "")
}

/// `name.match(/\S/)?.[0]`: the first character that isn't JS whitespace.
/// (JS matches one UTF-16 unit, so an astral first character is a lone
/// surrogate there; here it is the whole character.)
pub fn first_non_space(name: &str) -> Option<char> {
    name.chars()
        .find(|c| !claudius_agent::js::is_whitespace(*c))
}

/// JS `toUpperCase` of one character.
pub fn upper(c: char) -> String {
    c.to_uppercase().collect()
}

/// `(name.match(/\S/)?.[0] ?? fallback).toUpperCase()` (WorkspaceForm.tsx:184,
/// WorkspaceContextMenu.tsx:310).
pub fn derived_letter(name: &str, fallback: &str) -> String {
    match first_non_space(name) {
        Some(c) => upper(c),
        None => fallback.to_uppercase(),
    }
}

/// `letterFallback` (WorkspaceContextMenu.tsx:307): the letter icon's own
/// letter, else the name's first non-space character upper-cased, else `?`.
pub fn letter_fallback(ws: &WorkspaceInfo) -> String {
    match &ws.icon {
        Icon::Letter { letter, .. } => letter.clone(),
        Icon::Image { .. } | Icon::Other(_) => derived_letter(&ws.name, "?"),
    }
}

/// `s.slice(0, n)` in UTF-16 units, a lone surrogate's stand-in being one
/// (a surrogate pair cut in half is dropped whole; JS keeps its lone high
/// half).
pub fn utf16_prefix(s: &str, n: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for c in s.chars() {
        used += match js_string::lone_unit(c) {
            Some(_) => 1,
            None => c.len_utf16(),
        };
        if used > n {
            break;
        }
        out.push(c);
    }
    out
}

// ---- the directory picker's listing ----------------------------------------

/// One `entries[]` row of `GET /api/fs/dirs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub path: String,
    /// A macOS TCC-protected child of `$HOME` (the lock badge).
    pub protected: bool,
}

/// `Listing` (DirectoryPicker.tsx:29).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<DirEntry>,
    pub home: String,
}

/// The `needsAck` sentinel (DirectoryPicker.tsx:43).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NeedsAck {
    pub category: String,
    pub path: String,
}

/// What `GET /api/fs/dirs` answers with `res.ok`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirsReply {
    Listing(DirListing),
    NeedsAck(NeedsAck),
}

impl DirsReply {
    /// `res.json()` as `Listing | NeedsAck` (`isNeedsAck`: `needsAck ===
    /// true`).
    pub fn from_json(v: &Value) -> DirsReply {
        let s = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        if v.get("needsAck") == Some(&Value::Bool(true)) {
            return DirsReply::NeedsAck(NeedsAck {
                category: s(v, "category"),
                path: s(v, "path"),
            });
        }
        let entries = v
            .get("entries")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|e| DirEntry {
                        name: s(e, "name"),
                        path: s(e, "path"),
                        protected: e.get("protected").is_some_and(claudius_agent::js::truthy),
                    })
                    .collect()
            })
            .unwrap_or_default();
        DirsReply::Listing(DirListing {
            path: s(v, "path"),
            parent: v.get("parent").and_then(Value::as_str).map(str::to_owned),
            entries,
            home: s(v, "home"),
        })
    }
}

/// The TCC categories (`CATEGORY_DIRS`).
pub const TCC_CATEGORIES: [&str; 6] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Movies",
    "Music",
    "Pictures",
];

/// `categorizeFromHome` (DirectoryPicker.tsx:607): the category when
/// `abs_path` is `$HOME/<Cat>` or below.
pub fn categorize_from_home(abs_path: &str, home: &str) -> Option<&'static str> {
    if abs_path.is_empty() || home.is_empty() {
        return None;
    }
    let norm = home.strip_suffix('/').unwrap_or(home);
    let prefix = format!("{norm}/");
    let tail = abs_path.strip_prefix(&prefix)?;
    let first = tail.split('/').next().unwrap_or_default();
    if first.is_empty() {
        return None;
    }
    TCC_CATEGORIES.into_iter().find(|c| *c == first)
}

/// `tccHeadsUpCopy` (tcc-protected.ts:143): the heads-up's title and body.
/// An unknown category reads `undefined` there, as `folderLabel[category]`.
pub fn tcc_heads_up_copy(category: &str) -> (String, String) {
    let label = if TCC_CATEGORIES.contains(&category) {
        category
    } else {
        "undefined"
    };
    (
        format!("Allow Claudius to access {label}?"),
        format!(
            "macOS will ask permission next so Claudius can read files in your {label} folder. We need this only to let you pick a project from there."
        ),
    )
}

/// The heads-up's last line (DirectoryPicker.tsx:568).
pub const TCC_REVOKE_PREFIX: &str = "You can revoke access later in ";
pub const TCC_REVOKE_PATH: &str =
    "System Settings \u{2192} Privacy & Security \u{2192} Files and Folders";

/// The acknowledged categories' `localStorage` key (`TCC_ACK_STORAGE_KEY`).
pub const TCC_ACK_STORAGE_KEY: &str = "claudius.tcc.ack.v1";

/// `readAckedFromStorage` over the stored text: the keys whose value is
/// `true`, in order; anything else (not JSON, not an object) is none.
pub fn read_acked(raw: Option<&str>) -> Vec<String> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return Vec::new();
    };
    match claudius_agent::js::json_parse(raw) {
        Ok(Value::Object(m)) => m
            .into_iter()
            .filter(|(_, v)| *v == Value::Bool(true))
            .map(|(k, _)| k)
            .collect(),
        _ => Vec::new(),
    }
}

/// `persistAcked`'s text: `{"<cat>":true,…}` in the set's order.
pub fn acked_json(acked: &[String]) -> String {
    let mut m = Map::new();
    for k in acked {
        m.insert(k.clone(), Value::Bool(true));
    }
    claudius_agent::js::stringify(&Value::Object(m))
}

/// One breadcrumb.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub path: String,
}

/// `splitCrumbs` (DirectoryPicker.tsx:626): `/`, then one per segment.
pub fn split_crumbs(path: &str) -> Vec<Crumb> {
    let root = Crumb {
        label: "/".into(),
        path: "/".into(),
    };
    if path == "/" {
        return vec![root];
    }
    let mut out = vec![root];
    let mut cur = String::new();
    for p in path.split('/') {
        if p.is_empty() {
            continue;
        }
        cur.push('/');
        cur.push_str(p);
        out.push(Crumb {
            label: p.into(),
            path: cur.clone(),
        });
    }
    out
}

/// A model the form's picker lists (`/api/models`' `ModelInfo`,
/// ModelPicker.tsx:39).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelOption {
    pub value: String,
    pub resolved_model: Option<String>,
    pub display_name: String,
    pub description: String,
    pub supports_effort: bool,
    pub supports_fast_mode: bool,
}

impl ModelOption {
    /// `m.displayName || m.value` (ModelPicker.tsx:466).
    pub fn label(&self) -> &str {
        if self.display_name.is_empty() {
            &self.value
        } else {
            &self.display_name
        }
    }

    /// `models[]` of `GET /api/models`: the rows with a string `value`.
    pub fn list_from_json(v: &Value) -> Vec<ModelOption> {
        let s = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let rows = v
            .get("models")
            .and_then(Value::as_array)
            .or_else(|| v.as_array());
        rows.map(|a| {
            a.iter()
                .filter(|m| m.get("value").is_some_and(Value::is_string))
                .map(|m| ModelOption {
                    value: s(m, "value"),
                    resolved_model: m
                        .get("resolvedModel")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    display_name: s(m, "displayName"),
                    description: s(m, "description"),
                    supports_effort: m
                        .get("supportsEffort")
                        .is_some_and(claudius_agent::js::truthy),
                    supports_fast_mode: m
                        .get("supportsFastMode")
                        .is_some_and(claudius_agent::js::truthy),
                })
                .collect()
        })
        .unwrap_or_default()
    }
}

/// `stripOneMTag` (lib/shared/model-id.ts:63): a trailing `[1m]`, any case.
fn strip_one_m_tag(model: &str) -> Option<&str> {
    let t = claudius_agent::js::trim(model);
    let n = t.len();
    if n >= 4 && t.is_char_boundary(n - 4) && t[n - 4..].eq_ignore_ascii_case("[1m]") {
        Some(&t[..n - 4])
    } else {
        None
    }
}

fn bare_model_id(model: &str) -> String {
    let t = claudius_agent::js::trim(model);
    strip_one_m_tag(t).unwrap_or(t).to_lowercase()
}

/// `findModelEntry(models, current)` (lib/shared/model-id.ts:70): the index of
/// the row matching `current` (exact `value`, else for a `[1m]`-tagged id a
/// tag-insensitive `value` match, then `resolvedModel` preferring a
/// non-`"default"` row).
pub fn find_model_entry(models: &[ModelOption], current: &str) -> Option<usize> {
    if current.is_empty() {
        return None;
    }
    if let Some(i) = models.iter().position(|m| m.value == current) {
        return Some(i);
    }
    strip_one_m_tag(current)?;
    let want = bare_model_id(current);
    if let Some(i) = models.iter().position(|m| bare_model_id(&m.value) == want) {
        return Some(i);
    }
    let by_resolved: Vec<usize> = models
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            m.resolved_model
                .as_deref()
                .is_some_and(|r| !r.is_empty() && bare_model_id(r) == want)
        })
        .map(|(i, _)| i)
        .collect();
    by_resolved
        .iter()
        .copied()
        .find(|&i| models[i].value != "default")
        .or_else(|| by_resolved.first().copied())
}

/// `needsModelSearch(count)` (lib/shared/model-picker-filter.ts).
pub fn needs_model_search(count: usize) -> bool {
    count > 25
}

/// `filterModels(models, query)` (lib/shared/model-picker-filter.ts) on one
/// row: its name, `value` or `resolvedModel` contains `query`, any case.
pub fn model_matches(m: &ModelOption, query: &str) -> bool {
    let q = js_string::to_lower(claudius_agent::js::trim(query));
    let has = |s: &str| js_string::to_lower(s).contains(&q);
    has(&m.display_name) || has(&m.value) || m.resolved_model.as_deref().is_some_and(has)
}

/// A live-probed model entry (`GET /api/models/probe`'s `ProbeResult`,
/// ModelPicker.tsx:59).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeOption {
    pub value: String,
    pub display_name: String,
    pub description: String,
    pub ok: bool,
    pub error: Option<String>,
}

impl ProbeOption {
    /// `r.displayName || r.value`.
    pub fn label(&self) -> &str {
        if self.display_name.is_empty() {
            &self.value
        } else {
            &self.display_name
        }
    }

    /// `results[]` of `GET /api/models/probe`: rows with a string `value`.
    pub fn list_from_json(v: &Value) -> Vec<ProbeOption> {
        let s = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        v.get("results")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|r| r.get("value").is_some_and(Value::is_string))
                    .map(|r| ProbeOption {
                        value: s(r, "value"),
                        display_name: s(r, "displayName"),
                        description: s(r, "description"),
                        ok: r.get("ok").is_some_and(claudius_agent::js::truthy),
                        error: r.get("error").and_then(Value::as_str).map(str::to_owned),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}
