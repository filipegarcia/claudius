//! The `/skills` overlay's rules (`components/overlays/SkillsOverlay.tsx`):
//! the session's skills, agents and slash commands in three columns, each
//! skill with its source and token cost from `GET
//! /api/sessions/<id>/context` and its on/off override from `GET` / `POST
//! /api/settings/skill-overrides`. [`crate::view::skills::SkillsOverlayView`]
//! draws it.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::js;

/// `<Overlay … width={680}>`.
pub const WIDTH: f32 = 680.;
pub const TITLE: &str = "Skills, agents & commands";
pub const SUBTITLE: &str = "Reported by the active session";
/// The note over the skills (SkillsOverlay.tsx:130).
pub const TOGGLE_NOTE: &str = "Toggling applies to new sessions, not this one.";
/// An empty column's row.
pub const NONE: &str = "none";

/// `skillOverrides`: a skill's name to `"on"` / `"off"` (or whatever the
/// file holds).
pub type Overrides = BTreeMap<String, String>;

/// `SkillFrontmatter`: what the context route says about one skill.
#[derive(Clone, Debug, PartialEq)]
pub struct Frontmatter {
    pub name: String,
    pub source: String,
    /// `None`: absent, which `fmtTokens` prints as `undefined`.
    pub tokens: Option<f64>,
}

/// SkillsOverlay's `fmtTokens` (SkillsOverlay.tsx:18): `1.2k` from 1000,
/// lower-case and with no `M` step (not ContextOverlay's).
pub fn fmt_tokens(n: f64) -> String {
    if n >= 1000. {
        return format!("{}k", crate::context::to_fixed(n / 1000., 1));
    }
    js::number(n)
}

/// `d?.skills?.skillFrontmatter ?? []` of the context reply.
pub fn frontmatter_of(v: &Value) -> Vec<Frontmatter> {
    v.get("skills")
        .and_then(|s| s.get("skillFrontmatter"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|f| Frontmatter {
                    name: f
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    // React draws `undefined` / `null` as nothing.
                    source: match f.get("source") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Null) | None => String::new(),
                        Some(v) => v.to_string(),
                    },
                    tokens: f.get("tokens").and_then(Value::as_f64),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `d?.skillOverrides ?? {}`: the string values (a non-string can't equal
/// `"off"`, so it reads as on).
pub fn overrides_of(v: &Value) -> Overrides {
    v.get("skillOverrides")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                .collect()
        })
        .unwrap_or_default()
}

/// One skill row.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillRow {
    pub name: String,
    /// `overrides[s] === "off"`.
    pub off: bool,
    /// `{fm.source} · {fmtTokens(fm.tokens)}`, when the context reply
    /// lists the skill.
    pub meta: Option<String>,
    /// The toggle's tooltip.
    pub title: String,
    pub disabled: bool,
}

/// What a toggle click asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toggle {
    pub cwd: String,
    pub name: String,
    /// `isOff ? "on" : "off"`.
    pub value: &'static str,
}

/// The overlay's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkillsModel {
    pub agents: Vec<String>,
    pub skills: Vec<String>,
    pub slash_commands: Vec<String>,
    pub cwd: Option<String>,
    /// `null` until the context fetch settles.
    pub frontmatter: Option<Vec<Frontmatter>>,
    pub overrides: Overrides,
    /// A toggle POST is in flight: every toggle is disabled.
    pub toggle_pending: bool,
    /// Set by the first toggle: the mount-time overrides GET can no longer
    /// overwrite.
    pub has_toggled: bool,
    /// Why the last toggle didn't save (CC 2.1.327), until one does.
    pub toggle_error: Option<String>,
}

impl SkillsModel {
    pub fn new(
        agents: Vec<String>,
        skills: Vec<String>,
        slash_commands: Vec<String>,
        cwd: Option<String>,
    ) -> Self {
        SkillsModel {
            agents,
            skills,
            slash_commands,
            // `if (!cwd) return`: an empty cwd is none.
            cwd: cwd.filter(|c| !c.is_empty()),
            ..Default::default()
        }
    }

    /// The context fetch settled: `r.ok ? r.json() : null` → the
    /// frontmatter, `[]` for a failure.
    pub fn context_settled(&mut self, r: Result<Value, String>) {
        self.frontmatter = Some(r.as_ref().map(frontmatter_of).unwrap_or_default());
    }

    /// The overrides GET settled: `Some(reply)` (`None` for a non-ok
    /// answer, read as `{}`); a rejected fetch never calls this. Dropped
    /// once a toggle fired.
    pub fn overrides_loaded(&mut self, reply: Option<Value>) {
        if self.has_toggled {
            return;
        }
        self.overrides = reply.as_ref().map(overrides_of).unwrap_or_default();
    }

    /// A toggle click (SkillsOverlay.tsx:88): nothing without a cwd or
    /// while one is pending; else the POST to send.
    pub fn toggle(&mut self, name: &str) -> Option<Toggle> {
        let cwd = self.cwd.clone()?;
        if self.toggle_pending {
            return None;
        }
        self.has_toggled = true;
        let is_off = self.overrides.get(name).map(String::as_str) == Some("off");
        self.toggle_pending = true;
        Some(Toggle {
            cwd,
            name: name.to_owned(),
            value: if is_off { "on" } else { "off" },
        })
    }

    /// The toggle's POST settled: an ok reply's `skillOverrides ?? {}`
    /// replaces the overrides; a failure leaves them and says why.
    pub fn toggle_settled(&mut self, reply: Result<Value, String>) {
        match reply {
            Ok(v) => {
                self.overrides = overrides_of(&v);
                self.toggle_error = None;
            }
            Err(why) => self.toggle_error = Some(why),
        }
        self.toggle_pending = false;
    }

    /// Whether the toggle note shows (`cwd && skills.length > 0`).
    pub fn shows_note(&self) -> bool {
        self.cwd.is_some() && !self.skills.is_empty()
    }

    /// `Skills · {n}`.
    pub fn skills_heading(&self) -> String {
        format!("Skills \u{b7} {}", self.skills.len())
    }

    /// The skill rows, in the session's order.
    pub fn rows(&self) -> Vec<SkillRow> {
        self.skills
            .iter()
            .map(|s| {
                // `new Map(frontmatter.map(f => [f.name, f]))`: the last
                // entry of a name wins.
                let fm = self
                    .frontmatter
                    .as_ref()
                    .and_then(|f| f.iter().rev().find(|f| &f.name == s));
                let off = self.overrides.get(s).map(String::as_str) == Some("off");
                let title = if self.cwd.is_none() {
                    "Workspace not resolved yet \u{2014} toggling isn't available".to_owned()
                } else if off {
                    format!("{s} is off \u{2014} click to turn on")
                } else {
                    format!("{s} is on \u{2014} click to turn off")
                };
                SkillRow {
                    name: s.clone(),
                    off,
                    meta: fm.map(|f| {
                        let t = f
                            .tokens
                            .map(fmt_tokens)
                            .unwrap_or_else(|| "undefined".into());
                        format!("{} \u{b7} {t}", f.source)
                    }),
                    title,
                    disabled: self.cwd.is_none() || self.toggle_pending,
                }
            })
            .collect()
    }
}

/// `{title} · {items.length}` for the agents and slash commands columns.
pub fn column_heading(title: &str, n: usize) -> String {
    format!("{title} \u{b7} {n}")
}
