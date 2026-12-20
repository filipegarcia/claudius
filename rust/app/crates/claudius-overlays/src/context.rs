//! The `/context` overlay's rules (`components/overlays/ContextOverlay.tsx`,
//! opened by `/context` and `/skill-doctor`): the `GET
//! /api/sessions/<id>/context` reply as the overlay reads it, `fmtTokens`,
//! the category colors (`colorForCategory`), the stacked bar's segments, the
//! sorted sections and the "unused 7d" badge.
//! [`crate::view::context::ContextOverlayView`] draws it.

use claudius_theme::color::{self, Rgba};
use serde_json::Value;

use crate::js;

/// `<Overlay … width={760}>`.
pub const WIDTH: f32 = 760.;
/// The overlay's title.
pub const TITLE: &str = "Context window";
/// The skills section's note (ContextOverlay.tsx:351).
pub const SKILLS_NOTE: &str = "Sorted by context cost \u{2014} the priciest, least-essential skills to prune are usually at the top.";
/// Appended to [`SKILLS_NOTE`] when the weekly signal is there.
pub const SKILLS_NOTE_WEEKLY: &str = " Skills unused in the last 7 days are flagged.";
/// The MCP instructions section's note (ContextOverlay.tsx:300).
pub const MCP_INSTRUCTIONS_NOTE: &str =
    "Each server's estimated share of the \u{201c}MCP instructions\u{201d} row, sorted by cost.";
/// The "unused 7d" badge's `title` (ContextOverlay.tsx:370).
pub const UNUSED_TITLE: &str = "Not invoked in the last 7 days \u{2014} a prune candidate";

/// `Number.prototype.toLocaleString()` in en-US (`Intl.NumberFormat`'s
/// defaults, as the bar's tooltips print the token counts): the shortest
/// decimal that round-trips (what ICU starts from), rounded half away from
/// zero to at most three fraction digits, trailing zeros dropped, the whole
/// part in groups of three with `,`; `NaN`, `∞`, and a `-` on any negative
/// (`-0` too).
pub fn locale_number(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    let sign = if n.is_sign_negative() { "-" } else { "" };
    let a = n.abs();
    if a.is_infinite() {
        return format!("{sign}\u{221e}");
    }
    // Rust's `Display` for `f64` is the shortest round-trip, never in
    // exponent form.
    let shortest = format!("{a}");
    let (int, frac) = shortest.split_once('.').unwrap_or((&shortest, ""));
    let mut digits: Vec<u8> = int.bytes().chain(frac.bytes().take(3)).collect();
    let mut scale = frac.len().min(3);
    if frac.len() > 3 && frac.as_bytes()[3] >= b'5' {
        // Half away from zero: carry the one up.
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    while scale > 0 && digits.last() == Some(&b'0') {
        digits.pop();
        scale -= 1;
    }
    let (int, frac) = digits.split_at(digits.len() - scale);
    let mut out = String::from(sign);
    for (i, d) in int.iter().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(char::from(*d));
    }
    if !frac.is_empty() {
        out.push('.');
        out.extend(frac.iter().map(|d| char::from(*d)));
    }
    out
}

/// `Number.prototype.toFixed(digits)`: the exact value rounded to `digits`
/// places, a tie going to the larger magnitude (Rust's `{:.N}` rounds a
/// tie to even); `String(x)` from `1e21` up and for NaN / ±Infinity.
pub fn to_fixed(x: f64, digits: u32) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    let (sign, a) = if x < 0.0 { ("-", -x) } else { ("", x + 0.0) };
    if a.is_infinite() {
        return format!("{sign}Infinity");
    }
    if a >= 1e21 {
        return format!("{sign}{}", js::number(a));
    }
    // A tie is `a = j / 2^(digits + 1)` with `j` odd.
    let scaled = a * 2f64.powi(digits as i32 + 1);
    let body = if scaled.fract() == 0.0 && scaled % 2.0 == 1.0 {
        let n = ((scaled as u128) * 5u128.pow(digits)).div_ceil(2);
        let s = format!("{n:0>width$}", width = digits as usize + 1);
        let (int, frac) = s.split_at(s.len() - digits as usize);
        if digits == 0 {
            int.to_owned()
        } else {
            format!("{int}.{frac}")
        }
    } else {
        format!("{a:.prec$}", prec = digits as usize)
    };
    format!("{sign}{body}")
}

/// `fmtTokens` (ContextOverlay.tsx:83): `n` under 1000, `1.2K`, `1.23M`.
pub fn fmt_tokens(n: f64) -> String {
    if n < 1000. {
        return js::number(n);
    }
    if n < 1_000_000. {
        return format!("{}K", to_fixed(n / 1000., 1));
    }
    format!("{}M", to_fixed(n / 1_000_000., 2))
}

/// `Math.round`: halves go up.
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `isContextWindowExceeded` (lib/shared/context-overflow.ts): strictly
/// over 100%, never for a non-finite value.
pub fn is_context_window_exceeded(percentage: f64) -> bool {
    percentage.is_finite() && percentage > 100.
}

/// `COLOR_TOKEN_MAP` (ContextOverlay.tsx:104): the SDK's theme tokens.
pub const COLOR_TOKEN_MAP: [(&str, &str); 10] = [
    ("claude", "#d97757"),
    ("warning", "#f5a524"),
    ("permission", "#7c9ef4"),
    ("inactive", "#6b7280"),
    ("promptBorder", "#3a3a44"),
    ("purple_FOR_SUBAGENTS_ONLY", "#a78bfa"),
    ("text", "#e5e7eb"),
    ("error", "#ef4444"),
    ("success", "#22c55e"),
    ("info", "#38bdf8"),
];

/// `FALLBACK_PALETTE` (ContextOverlay.tsx:117).
pub const FALLBACK_PALETTE: [&str; 10] = [
    "#60a5fa", "#34d399", "#fbbf24", "#f472b6", "#a78bfa", "#fb923c", "#22d3ee", "#f87171",
    "#a3e635", "#e879f9",
];

/// `isCssColor` (ContextOverlay.tsx:122): a 3/4/6/8-digit hex, or an
/// `rgb(` / `rgba(` / `hsl(` / `hsla(` prefix (case-insensitive).
pub fn is_css_color(s: &str) -> bool {
    if let Some(hex) = s.strip_prefix('#')
        && matches!(hex.len(), 3 | 4 | 6 | 8)
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    ["rgb(", "rgba(", "hsl(", "hsla("]
        .iter()
        .any(|p| lower.starts_with(p))
}

/// `hashIndex` (ContextOverlay.tsx:133): `h = (h * 31 + charCodeAt(i)) | 0`
/// over the UTF-16 units, then `Math.abs(h) % mod`.
pub fn hash_index(s: &str, m: usize) -> usize {
    let mut h: i32 = 0;
    for u in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(i32::from(u));
    }
    (i64::from(h).unsigned_abs() % m as u64) as usize
}

/// `colorForCategory` (ContextOverlay.tsx:139): the SDK's color when it is
/// CSS, its theme token's hex, or the name's palette pick.
pub fn color_for_category(name: &str, sdk_color: Option<&str>) -> String {
    if let Some(c) = sdk_color.filter(|c| !c.is_empty()) {
        if is_css_color(c) {
            return c.to_owned();
        }
        if let Some((_, hex)) = COLOR_TOKEN_MAP.iter().find(|(k, _)| *k == c) {
            return (*hex).to_owned();
        }
    }
    FALLBACK_PALETTE[hash_index(name, FALLBACK_PALETTE.len())].to_owned()
}

/// A CSS color as GPUI draws it: hex and `rgb()` / `rgba()` parse; an
/// `hsl()` the browser would draw falls back to the name's palette pick.
pub fn paint(css: &str, name: &str) -> Rgba {
    color::parse(css)
        .or_else(|| color::parse(FALLBACK_PALETTE[hash_index(name, FALLBACK_PALETTE.len())]))
        .unwrap_or(Rgba::TRANSPARENT)
}

// ---- the reply ------------------------------------------------------------

fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.)
}

fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => js::number(n.as_f64().unwrap_or(0.)),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn opt_text(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        None | Some(Value::Null) => None,
        Some(_) => Some(text(v, key)),
    }
}

fn truthy(v: &Value, key: &str) -> bool {
    match v.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0. && !n.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
        _ => false,
    }
}

fn list<T>(v: &Value, key: &str, f: impl Fn(&Value) -> T) -> Vec<T> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().map(f).collect())
        .unwrap_or_default()
}

/// Classification of a `/context` category row (`lib/shared/context-bar.ts`, CC 2.1.334).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextRowKind {
    Used,
    Buffer,
    Free,
    Deferred,
}

impl ContextRowKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ContextRowKind::Used => "used",
            ContextRowKind::Buffer => "buffer",
            ContextRowKind::Free => "free",
            ContextRowKind::Deferred => "deferred",
        }
    }

    /// Legend badge label (ContextOverlay.tsx:275): `None` for `used`,
    /// `"reserved"` for `buffer`, `"free"` / `"deferred"` otherwise.
    pub fn badge_label(self) -> Option<&'static str> {
        match self {
            ContextRowKind::Used => None,
            ContextRowKind::Buffer => Some("reserved"),
            ContextRowKind::Free => Some("free"),
            ContextRowKind::Deferred => Some("deferred"),
        }
    }
}

/// `classifyContextCategory` (`lib/shared/context-bar.ts:45-60`, CC 2.1.334):
/// `kind` wins when known; falls back to stable `id`, then `isDeferred`,
/// then English `name` when `id` is absent.
pub fn classify_context_category(c: &Category) -> ContextRowKind {
    match c.kind.as_deref() {
        Some("used") => return ContextRowKind::Used,
        Some("buffer") => return ContextRowKind::Buffer,
        Some("free") => return ContextRowKind::Free,
        Some("deferred") => return ContextRowKind::Deferred,
        _ => {}
    }
    if let Some(id) = c.id.as_deref().filter(|s| !s.is_empty()) {
        if id == "free_space" {
            return ContextRowKind::Free;
        }
        if id == "autocompact_buffer" || id == "compact_buffer" {
            return ContextRowKind::Buffer;
        }
    }
    if c.is_deferred {
        return ContextRowKind::Deferred;
    }
    if c.id.as_deref().is_none_or(str::is_empty) {
        let name = js::trim(&c.name).to_lowercase();
        if name == "free space" {
            return ContextRowKind::Free;
        }
        if name == "autocompact buffer" || name == "compact buffer" {
            return ContextRowKind::Buffer;
        }
    }
    ContextRowKind::Used
}

/// `mcpToolDeferralActive` (`lib/shared/context-bar.ts:125-129`, CC 2.1.335):
/// true when `mcp_tools_deferred` is present, or (for older CLIs without ids)
/// any category is classified as `deferred`. `system_tools_deferred` alone does
/// not count.
pub fn mcp_tool_deferral_active(categories: &[Category]) -> bool {
    if categories
        .iter()
        .any(|c| c.id.as_deref() == Some("mcp_tools_deferred"))
    {
        return true;
    }
    if categories
        .iter()
        .any(|c| c.id.as_deref().is_some_and(|id| !id.is_empty()))
    {
        return false;
    }
    categories
        .iter()
        .any(|c| classify_context_category(c) == ContextRowKind::Deferred)
}

/// `mcpToolLabel` (`lib/shared/context-bar.ts:131-136`, CC 2.1.335):
/// `"deferred"` only when MCP deferral is active AND `isLoaded === false`.
pub fn mcp_tool_label(tool: &McpTool, categories: &[Category]) -> &'static str {
    if tool.is_loaded_explicit == Some(false) && mcp_tool_deferral_active(categories) {
        "deferred"
    } else {
        "loaded"
    }
}

/// One `categories` row.
#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    /// SDK 0.3.304's stable row id.
    pub id: Option<String>,
    pub name: String,
    pub tokens: f64,
    pub color: Option<String>,
    pub is_deferred: bool,
    /// SDK 0.3.268: `used` / `free` / `buffer` / `deferred`.
    pub kind: Option<String>,
}

impl Category {
    /// `colorForCategory(c.name, c.color)`.
    pub fn css_color(&self) -> String {
        color_for_category(&self.name, self.color.as_deref())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemoryFile {
    pub path: String,
    pub kind: String,
    pub tokens: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct McpTool {
    pub name: String,
    pub server_name: String,
    pub tokens: f64,
    pub is_loaded: bool,
    /// Explicit boolean value of `isLoaded` from JSON (`None` when omitted),
    /// so `mcp_tool_label` distinguishes `isLoaded: false` from `undefined`.
    pub is_loaded_explicit: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct McpInstruction {
    pub server_name: String,
    pub tokens: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentCost {
    pub agent_type: String,
    pub source: String,
    pub plugin_id: Option<String>,
    pub path: Option<String>,
    pub tokens: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeferredTool {
    pub name: String,
    pub tokens: f64,
    pub is_loaded: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SkillCost {
    pub name: String,
    pub source: String,
    pub tokens: f64,
    pub plugin_name: Option<String>,
    pub plugin_id: Option<String>,
    pub path: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skills {
    pub total_skills: f64,
    pub included_skills: f64,
    pub tokens: f64,
    pub skill_frontmatter: Vec<SkillCost>,
}

/// `ContextResponse`, read leniently: a missing list is empty (the TS
/// would throw on `data.memoryFiles.length`).
#[derive(Clone, Debug, PartialEq)]
pub struct ContextData {
    pub categories: Vec<Category>,
    pub total_tokens: f64,
    pub max_tokens: f64,
    pub raw_max_tokens: f64,
    pub percentage: f64,
    pub model: String,
    pub memory_files: Vec<MemoryFile>,
    pub mcp_tools: Vec<McpTool>,
    pub mcp_instructions: Vec<McpInstruction>,
    pub agents: Vec<AgentCost>,
    pub deferred_builtin_tools: Vec<DeferredTool>,
    pub skills: Option<Skills>,
    /// `null` / absent: the signal is unavailable (no badge).
    pub weekly_used_skills: Option<Vec<String>>,
}

impl ContextData {
    pub fn from_json(v: &Value) -> ContextData {
        let skills = v.get("skills").filter(|s| s.is_object()).map(|s| Skills {
            total_skills: num(s, "totalSkills"),
            included_skills: num(s, "includedSkills"),
            tokens: num(s, "tokens"),
            skill_frontmatter: list(s, "skillFrontmatter", |f| SkillCost {
                name: text(f, "name"),
                source: text(f, "source"),
                tokens: num(f, "tokens"),
                plugin_name: opt_text(f, "pluginName"),
                plugin_id: opt_text(f, "pluginId"),
                path: opt_text(f, "path"),
            }),
        });
        ContextData {
            categories: list(v, "categories", |c| Category {
                id: opt_text(c, "id"),
                name: text(c, "name"),
                tokens: num(c, "tokens"),
                color: opt_text(c, "color"),
                is_deferred: truthy(c, "isDeferred"),
                kind: opt_text(c, "kind"),
            }),
            total_tokens: num(v, "totalTokens"),
            max_tokens: num(v, "maxTokens"),
            raw_max_tokens: num(v, "rawMaxTokens"),
            percentage: num(v, "percentage"),
            model: text(v, "model"),
            memory_files: list(v, "memoryFiles", |f| MemoryFile {
                path: text(f, "path"),
                kind: text(f, "type"),
                tokens: num(f, "tokens"),
            }),
            mcp_tools: list(v, "mcpTools", |t| McpTool {
                name: text(t, "name"),
                server_name: text(t, "serverName"),
                tokens: num(t, "tokens"),
                is_loaded: truthy(t, "isLoaded"),
                is_loaded_explicit: t.get("isLoaded").and_then(Value::as_bool),
            }),
            mcp_instructions: list(v, "mcpInstructions", |m| McpInstruction {
                server_name: text(m, "serverName"),
                tokens: num(m, "tokens"),
            }),
            agents: list(v, "agents", |a| AgentCost {
                agent_type: text(a, "agentType"),
                source: text(a, "source"),
                plugin_id: opt_text(a, "pluginId").filter(|p| !p.is_empty()),
                path: opt_text(a, "path"),
                tokens: num(a, "tokens"),
            }),
            deferred_builtin_tools: list(v, "deferredBuiltinTools", |t| DeferredTool {
                name: text(t, "name"),
                tokens: num(t, "tokens"),
                is_loaded: truthy(t, "isLoaded"),
            }),
            skills,
            weekly_used_skills: v
                .get("weeklyUsedSkills")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|s| s.as_str().map(str::to_owned).unwrap_or_default())
                        .collect()
                }),
        }
    }

    /// The header line's left half (ContextOverlay.tsx:217):
    /// `fmtTokens(total)`, then ` / {fmtTokens(max)} tokens · {percentage}%`.
    pub fn header_used(&self) -> (String, String) {
        (
            fmt_tokens(self.total_tokens),
            format!(
                " / {} tokens \u{b7} {}%",
                fmt_tokens(self.max_tokens),
                js::number(self.percentage)
            ),
        )
    }

    /// `raw cap {fmtTokens(rawMaxTokens)}`.
    pub fn raw_cap(&self) -> String {
        format!("raw cap {}", fmt_tokens(self.raw_max_tokens))
    }

    /// The exceeded banner's headline, when the window is exceeded.
    pub fn exceeded_headline(&self) -> Option<String> {
        is_context_window_exceeded(self.percentage).then(|| {
            format!(
                "Context window exceeded \u{2014} {}% full",
                js::number(js_round(self.percentage))
            )
        })
    }

    /// The exceeded banner's paragraph (ContextOverlay.tsx:201-210), one
    /// run per inline `<span>`: the `font-medium` headline, the `{" "}`
    /// after it, then the `opacity-80` sentence with its two `font-mono`
    /// commands.
    pub fn exceeded_runs(&self) -> Option<Vec<BannerRun>> {
        let headline = self.exceeded_headline()?;
        let run = |text: &str, medium: bool, dim: bool, mono: bool| BannerRun {
            text: text.to_owned(),
            medium,
            dim,
            mono,
        };
        Some(vec![
            run(&headline, true, false, false),
            run(" ", false, false, false),
            run(
                "\u{2014} over the model's context limit. Run ",
                false,
                true,
                false,
            ),
            run("/compact", false, true, true),
            run(" to summarize, or ", false, true, false),
            run("/clear", false, true, true),
            run(" to start fresh, to continue.", false, true, false),
        ])
    }

    /// The stacked bar (`ContextOverlay.tsx:447`, `lib/shared/context-bar.ts`,
    /// CC 2.1.334): colored `used` segments, the free filler, and one trailing
    /// reserved segment for compaction-buffer rows (`autocompact_buffer` /
    /// `compact_buffer`). `deferred` rows stay out of the bar.
    pub fn bar(&self) -> Bar {
        let denom = self.max_tokens.max(self.total_tokens).max(1.);
        let used = (self.total_tokens / denom).min(1.);
        let mut used_cats: Vec<&Category> = Vec::new();
        let mut buffer_cats: Vec<&Category> = Vec::new();
        let mut free_row_tokens: Option<f64> = None;
        for c in &self.categories {
            match classify_context_category(c) {
                ContextRowKind::Used => {
                    if c.tokens > 0. {
                        used_cats.push(c);
                    }
                }
                ContextRowKind::Buffer => {
                    if c.tokens > 0. {
                        buffer_cats.push(c);
                    }
                }
                ContextRowKind::Free => {
                    free_row_tokens = Some(free_row_tokens.unwrap_or(0.) + c.tokens.max(0.));
                }
                ContextRowKind::Deferred => {}
            }
        }
        sort_desc(&mut used_cats, |c| c.tokens);
        let buffer_tokens: f64 = buffer_cats.iter().map(|c| c.tokens).sum();
        let free_tokens = free_row_tokens
            .unwrap_or_else(|| (self.max_tokens - self.total_tokens - buffer_tokens).max(0.));
        let buffer_name = buffer_cats
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join(" + ");
        let segments = used_cats
            .into_iter()
            .filter_map(|c| {
                let share = c.tokens / denom;
                (share > 0.).then(|| Segment {
                    key: c.id.clone().unwrap_or_else(|| c.name.clone()),
                    name: c.name.clone(),
                    color: c.css_color(),
                    share,
                    // ContextOverlay.tsx:492.
                    title: format!(
                        "{} \u{b7} {} tok ({}% of used)",
                        c.name,
                        locale_number(c.tokens),
                        js::number(js_round(c.tokens / self.total_tokens.max(1.) * 100.))
                    ),
                })
            })
            .collect();
        let pct = js::number(js_round(used * 100.));
        let buffer_share = if buffer_tokens > 0. {
            buffer_tokens / denom
        } else {
            0.
        };
        let buffer_title = (buffer_tokens > 0.).then(|| {
            format!(
                "{buffer_name} \u{b7} {} tok (reserved)",
                locale_number(buffer_tokens)
            )
        });
        let buffer_line =
            (buffer_tokens > 0.).then(|| format!("{} reserved \u{b7} ", fmt_tokens(buffer_tokens)));
        let aria = if buffer_tokens > 0. {
            format!(
                "{pct} percent of context used, {} tokens reserved",
                locale_number(buffer_tokens)
            )
        } else {
            format!("{pct} percent of context used")
        };
        Bar {
            segments,
            free: free_tokens > 0.,
            // ContextOverlay.tsx:501.
            free_title: format!("Free space \u{b7} {} tok", locale_number(free_tokens)),
            buffer_share,
            buffer_tokens,
            buffer_title,
            buffer_line,
            used_pct: format!("{pct}%"),
            used_line: format!(
                " used \u{b7} {} / {} tokens",
                fmt_tokens(self.total_tokens),
                fmt_tokens(self.max_tokens)
            ),
            free_line: format!("{} free", fmt_tokens(free_tokens)),
            aria,
        }
    }

    /// `mcpInstructions`, biggest first.
    pub fn sorted_mcp_instructions(&self) -> Vec<McpInstruction> {
        let mut v = self.mcp_instructions.clone();
        sort_desc(&mut v, |m| m.tokens);
        v
    }

    /// `agents`, biggest first.
    pub fn sorted_agents(&self) -> Vec<AgentCost> {
        let mut v = self.agents.clone();
        sort_desc(&mut v, |a| a.tokens);
        v
    }

    /// The skills section, when it lists any: its heading and rows,
    /// biggest first.
    pub fn skills_section(&self) -> Option<(String, Vec<SkillRow>)> {
        let s = self
            .skills
            .as_ref()
            .filter(|s| !s.skill_frontmatter.is_empty())?;
        let heading = format!(
            "Skills ({}/{} loaded \u{b7} {})",
            js::number(s.included_skills),
            js::number(s.total_skills),
            fmt_tokens(s.tokens)
        );
        let mut rows = s.skill_frontmatter.clone();
        sort_desc(&mut rows, |r| r.tokens);
        let rows = rows
            .into_iter()
            .map(|s| SkillRow {
                unused: self.skill_unused(&s.name),
                skill: s,
            })
            .collect();
        Some((heading, rows))
    }

    /// Whether the weekly signal is there (the note's second sentence).
    pub fn has_weekly(&self) -> bool {
        self.weekly_used_skills.is_some()
    }

    /// "unused 7d": only with the weekly signal, and when no used name
    /// matches case-insensitively (unknown isn't unused).
    pub fn skill_unused(&self, name: &str) -> bool {
        let Some(used) = &self.weekly_used_skills else {
            return false;
        };
        let lower = js::lower(name);
        !used.iter().any(|u| js::lower(u) == lower)
    }
}

/// One run of the exceeded banner's paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BannerRun {
    pub text: String,
    /// `font-medium`.
    pub medium: bool,
    /// Inside the `opacity-80` span.
    pub dim: bool,
    /// `font-mono`.
    pub mono: bool,
}

/// A skills row and its badge.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillRow {
    pub skill: SkillCost,
    pub unused: bool,
}

/// `[...xs].sort((a, b) => b.tokens - a.tokens)`: stable, biggest first.
fn sort_desc<T>(v: &mut [T], key: impl Fn(&T) -> f64) {
    v.sort_by(|a, b| {
        let d = key(b) - key(a);
        if d > 0. {
            std::cmp::Ordering::Greater
        } else if d < 0. {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Equal
        }
    });
}

/// One colored segment of the bar.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub key: String,
    pub name: String,
    /// The CSS color (`colorForCategory`).
    pub color: String,
    /// The share of the bar's width, 0..=1.
    pub share: f64,
    /// Its `title`: `{name} · {tokens} tok ({n}% of used)`.
    pub title: String,
}

/// `StackedBar`'s content.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub segments: Vec<Segment>,
    /// The striped free-space filler.
    pub free: bool,
    /// The filler's `title`: `Free space · {free} tok`.
    pub free_title: String,
    /// Trailing reserved compaction-buffer share of the bar's width, 0..=1.
    pub buffer_share: f64,
    /// Total tokens reserved for the compaction buffer.
    pub buffer_tokens: f64,
    /// The buffer segment's `title`: `{names} · {tokens} tok (reserved)`.
    pub buffer_title: Option<String>,
    /// `{buffer} reserved · ` when `buffer_tokens > 0`.
    pub buffer_line: Option<String>,
    /// `{Math.round(used * 100)}%`.
    pub used_pct: String,
    /// ` used · {total} / {max} tokens`.
    pub used_line: String,
    /// `{free} free`.
    pub free_line: String,
    pub aria: String,
}

/// What the overlay shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextModel {
    /// Starts true (`useState(true)`), and stays so without a session.
    pub loading: bool,
    pub error: Option<String>,
    pub data: Option<ContextData>,
}

impl ContextModel {
    /// The overlay as it opens: loading.
    pub fn new() -> Self {
        ContextModel {
            loading: true,
            error: None,
            data: None,
        }
    }

    /// The fetch settled: `setData(d); setError(null)` or `setError(msg)`,
    /// then `setLoading(false)`. A failed refetch keeps the last data.
    pub fn settle(&mut self, r: Result<Value, String>) {
        match r {
            Ok(v) => {
                self.data = Some(ContextData::from_json(&v));
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
    }

    /// `/context · ${data?.model ?? ""}`.
    pub fn subtitle(&self) -> String {
        format!(
            "/context \u{b7} {}",
            self.data.as_ref().map(|d| d.model.as_str()).unwrap_or("")
        )
    }
}
