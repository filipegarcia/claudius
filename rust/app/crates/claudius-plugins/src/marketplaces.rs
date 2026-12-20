//! The Marketplaces section's rules (U13p2): `MarketplacesSection`,
//! `SourceRow`, `ExtraList` and `PolicyList` of `app/plugins/page.tsx`
//! (:1031-1315), `plugin-ref-lint.ts`'s `lintMarketplaceRef`, and the
//! `marketplaces` POST of `usePlugins.ts` (:128-158). The name lint is
//! `claudius_core::plugins::lint_marketplace_name` (the server's own).
//!
//! What the user types as a source (a repo, a URL) is data: it is trimmed,
//! linted as text and put in the request's body. Nothing here fetches it,
//! runs it or hands it to a shell.

use claudius_agent::js;
use serde_json::{Map, Value};

/// The section's heading (page.tsx:1057).
pub const HEADING: &str = "Marketplaces";

/// The section's intro (page.tsx:1060-1062); its `<code>` run is plain
/// text here.
pub const INTRO: &str = "Pre-register named marketplaces so plugin@name refs resolve. Rich source fields (auth headers, npm registries, monorepo paths) are preserved but edited in settings.json directly.";

/// The extra list's title (page.tsx:1158).
pub const EXTRA_TITLE: &str = "Extra known marketplaces";

/// The line that stands for the add form while legacy entries are stored
/// (page.tsx:1188).
pub const LEGACY_LINE: &str =
    "Legacy string entries present \u{2014} remove them above before adding named marketplaces.";

/// The section's closing note (page.tsx:1083-1084).
pub const POLICY_NOTE: &str = "The allowed/blocked lists are enterprise policy \u{2014} honored only from managed settings. Shown here read-only; remove clears a stale or legacy entry.";

/// An empty policy list (page.tsx:1279).
pub const NONE: &str = "None.";

/// A source without a label (page.tsx:1094).
pub const EMPTY_LABEL: &str = "(empty)";

/// The name field's placeholder (page.tsx:1202).
pub const NAME_PLACEHOLDER: &str = "name";

/// The remove buttons' `title` (page.tsx:1178, :1296).
pub const REMOVE_TITLE: &str = "Remove";

/// The add button's `title` (page.tsx:1227).
pub const ADD_TITLE: &str = "Add";

/// The `title` of a row's helper mark (page.tsx:1112).
pub const HELPER_TITLE: &str = "headersHelper command (hidden)";

/// The helper mark (page.tsx:1113).
pub const HELPER_MARK: &str = "\u{2699}";

/// The legacy badge (page.tsx:1100).
pub const LEGACY_BADGE: &str = "legacy";

/// `res.error ?? "Failed to add"` (page.tsx:1151) and `r.error ?? "Failed
/// to remove"` (:1174, :1292). The hook always answers an error for a
/// refusal (`err?.error ?? \`HTTP ${res.status}\``), so the page never
/// shows these.
pub const FAILED_TO_ADD: &str = "Failed to add";
pub const FAILED_TO_REMOVE: &str = "Failed to remove";

/// The add form's source kind: the `<select>`'s two options
/// (page.tsx:1212-1213).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Github,
    Url,
}

impl Kind {
    /// The options' order.
    pub const ALL: [Kind; 2] = [Kind::Github, Kind::Url];

    /// The option's value and text.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Github => "github",
            Kind::Url => "url",
        }
    }

    /// The source field's placeholder (page.tsx:1218).
    pub fn placeholder(self) -> &'static str {
        match self {
            Kind::Github => "owner/repo",
            Kind::Url => "https://\u{2026}/marketplace.json",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Kind::Github => 0,
            Kind::Url => 1,
        }
    }
}

/// One of the two policy lists (page.tsx:1072-1081).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Policy {
    Strict,
    Blocked,
}

impl Policy {
    /// The lists' order on the page.
    pub const ALL: [Policy; 2] = [Policy::Strict, Policy::Blocked];

    /// The request's `list`.
    pub fn as_str(self) -> &'static str {
        match self {
            Policy::Strict => "strict",
            Policy::Blocked => "blocked",
        }
    }

    /// The list's title (page.tsx:1073, :1078).
    pub fn title(self) -> &'static str {
        match self {
            Policy::Strict => "Allowed sources (strictKnownMarketplaces)",
            Policy::Blocked => "Blocked sources (blockedMarketplaces)",
        }
    }
}

/// `MarketplaceSourceView` (marketplace-settings.ts:33): one redacted
/// source as the route lists it. Header values and the helper's text never
/// reach the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceView {
    pub kind: String,
    pub label: String,
    /// Header names only.
    pub header_keys: Vec<String>,
    pub has_headers_helper: bool,
    pub legacy: bool,
}

impl SourceView {
    pub fn from_json(v: &Value) -> SourceView {
        let text = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        SourceView {
            kind: text("kind"),
            label: text("label"),
            header_keys: v
                .get("headerKeys")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|k| js::to_string(Some(k))).collect())
                .unwrap_or_default(),
            has_headers_helper: v.get("hasHeadersHelper").is_some_and(js::truthy),
            legacy: v.get("legacy").is_some_and(js::truthy),
        }
    }

    /// `view.label || "(empty)"` (page.tsx:1094).
    pub fn shown_label(&self) -> &str {
        if self.label.is_empty() {
            EMPTY_LABEL
        } else {
            &self.label
        }
    }

    /// The key mark, `🔑 <n>`, for a source with auth headers
    /// (page.tsx:1103-1108).
    pub fn headers_mark(&self) -> Option<String> {
        (!self.header_keys.is_empty()).then(|| format!("\u{1f511} {}", self.header_keys.len()))
    }

    /// The key mark's `title` (page.tsx:1106): the names, never the values.
    pub fn headers_title(&self) -> String {
        format!(
            "Auth headers: {} (values hidden)",
            self.header_keys.join(", ")
        )
    }

    /// The `expected` payload for `remove-policy` (usePlugins.ts:183):
    /// `{ kind, label, headerKeys, hasHeadersHelper }`.
    pub fn to_expected_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("kind".into(), self.kind.clone().into());
        o.insert("label".into(), self.label.clone().into());
        o.insert(
            "headerKeys".into(),
            Value::Array(
                self.header_keys
                    .iter()
                    .map(|k| Value::String(k.clone()))
                    .collect(),
            ),
        );
        o.insert("hasHeadersHelper".into(), self.has_headers_helper.into());
        Value::Object(o)
    }
}

/// `policyEntryMatches` (marketplace-settings.ts): whether two redacted policy
/// entries describe the same entry (kind, label, headerKeys, hasHeadersHelper).
pub fn policy_entry_matches(a: &SourceView, b: &SourceView) -> bool {
    a.kind == b.kind
        && a.label == b.label
        && a.header_keys == b.header_keys
        && a.has_headers_helper == b.has_headers_helper
}

/// Confirmation message for removing an extra marketplace (page.tsx:1339).
pub fn confirm_remove_extra(name: &str, label: &str) -> String {
    if label.is_empty() {
        format!("Remove marketplace \"{name}\" from settings?")
    } else {
        format!("Remove marketplace \"{name}\" ({label}) from settings?")
    }
}

/// Confirmation message for removing a policy marketplace entry (page.tsx:1474).
pub fn confirm_remove_policy(list: Policy, view: &SourceView) -> String {
    format!(
        "Remove the {} source \"{}\" from {}?",
        view.kind,
        view.shown_label(),
        list.title()
    )
}

/// `ExtraMarketplaceView` (marketplace-settings.ts:46): a named source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtraView {
    /// What `plugin@<name>` refs resolve against.
    pub name: String,
    pub source: SourceView,
}

impl ExtraView {
    pub fn from_json(v: &Value) -> ExtraView {
        ExtraView {
            name: v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            source: SourceView::from_json(v),
        }
    }
}

/// `lintMarketplaceRef(ref, { allowWildcard })` (plugin-ref-lint.ts:101):
/// whitespace is always refused; the owner wildcard only where it isn't a
/// matcher.
pub fn lint_marketplace_ref(r: &str, allow_wildcard: bool) -> Option<String> {
    let trimmed = js::trim(r);
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().any(js::is_whitespace) {
        return Some("A marketplace reference can't contain spaces.".into());
    }
    if !allow_wildcard && trimmed.ends_with("/*") {
        return Some(
            "The \u{201c}owner/*\u{201d} wildcard only matches inside blocked/strict policy lists \u{2014} here it's taken literally and fails to clone. Name a single owner/repo instead.".into(),
        );
    }
    None
}

/// `draftSource` (page.tsx:1137): `{source: "github", repo}` or
/// `{source: "url", url}` over the trimmed text.
pub fn draft_source(kind: Kind, reference: &str) -> Value {
    let mut o = Map::new();
    o.insert("source".into(), kind.as_str().into());
    let key = match kind {
        Kind::Github => "repo",
        Kind::Url => "url",
    };
    o.insert(key.into(), js::trim(reference).into());
    Value::Object(o)
}

/// The official marketplace's GitHub source (plugin-ref-lint.ts:226).
pub const OFFICIAL_MARKETPLACE_REPO: &str = "anthropics/claude-plugins-official";

const ANTHROPIC_WEB_APEXES: [&str; 3] = ["claude.com", "claude.ai", "anthropic.com"];
const ANTHROPIC_WEB_SUBDOMAINS: [&str; 5] = ["www", "docs", "code", "support", "help"];

/// Classification of an Anthropic web URL (plugin-ref-lint.ts:265).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnthropicUrlKind {
    Website,
    OfficialRepo,
}

/// Parses an `http:` or `https:` URL into `(host, pathname, query)` using
/// standard URL authority/path/query boundaries (so `https://claude.com@evil.example/`
/// yields host `evil.example`, not `claude.com`).
fn parse_http_url(input: &str) -> Option<(String, &str, &str)> {
    let rest = if input.len() >= 7 && input[..7].eq_ignore_ascii_case("http://") {
        &input[7..]
    } else if input.len() >= 8 && input[..8].eq_ignore_ascii_case("https://") {
        &input[8..]
    } else {
        return None;
    };
    // Strip fragment first.
    let without_frag = rest.split_once('#').map_or(rest, |(a, _)| a);
    // Split authority from path+query.
    let auth_end = without_frag.find(['/', '?']).unwrap_or(without_frag.len());
    let authority = &without_frag[..auth_end];
    if authority.is_empty() || authority.chars().any(js::is_whitespace) {
        return None;
    }
    // Strip userinfo (`user:pass@`).
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if hostport.is_empty() {
        return None;
    }
    // Strip port (`:8080`), respecting IPv6 `[...]`.
    let host_raw = if hostport.starts_with('[') {
        hostport.split_once(']')?.0.strip_prefix('[')?
    } else {
        hostport.split_once(':').map_or(hostport, |(h, _)| h)
    };
    if host_raw.is_empty() {
        return None;
    }
    let host = host_raw.to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host).to_owned();
    let after_auth = &without_frag[auth_end..];
    let (pathname, query) = after_auth.split_once('?').unwrap_or((after_auth, ""));
    Some((host, pathname, query))
}

/// First value of `key` in a `URLSearchParams`-style query string.
fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return Some(v);
        }
    }
    None
}

/// `anthropicWebUrlKind(url)` (plugin-ref-lint.ts:265, CC 2.1.346):
/// refuses Anthropic HTML website URLs and the official repo's HTML pages
/// (root, `/tree/...`, `/blob/...` without `?raw=true`), while allowing raw
/// catalog URLs and other Anthropic subdomains (e.g. `downloads.claude.ai`).
pub fn anthropic_web_url_kind(url: &str) -> Option<AnthropicUrlKind> {
    let (host, pathname, query) = parse_http_url(js::trim(url))?;
    for apex in ANTHROPIC_WEB_APEXES {
        if host == apex {
            return Some(AnthropicUrlKind::Website);
        }
        if let Some(sub) = host.strip_suffix(apex).and_then(|p| p.strip_suffix('.'))
            && ANTHROPIC_WEB_SUBDOMAINS.contains(&sub)
        {
            return Some(AnthropicUrlKind::Website);
        }
    }
    if host == "github.com" || host == "www.github.com" {
        let segments: Vec<&str> = pathname.split('/').filter(|s| !s.is_empty()).collect();
        if segments.len() >= 2
            && segments[0].eq_ignore_ascii_case("anthropics")
            && segments[1]
                .to_ascii_lowercase()
                .strip_suffix(".git")
                .unwrap_or(&segments[1].to_ascii_lowercase())
                == "claude-plugins-official"
        {
            if segments.len() == 2 {
                return Some(AnthropicUrlKind::OfficialRepo);
            }
            let view = segments[2].to_ascii_lowercase();
            if (view == "tree" || view == "blob") && query_param(query, "raw") != Some("true") {
                return Some(AnthropicUrlKind::OfficialRepo);
            }
        }
    }
    None
}

/// `isAnthropicWebUrl(url)` (plugin-ref-lint.ts:302).
pub fn is_anthropic_web_url(url: &str) -> bool {
    anthropic_web_url_kind(url).is_some()
}

/// `lintMarketplaceUrl(url)` (plugin-ref-lint.ts:313, CC 2.1.346).
pub fn lint_marketplace_url(url: &str) -> Option<String> {
    let trimmed = js::trim(url);
    if trimmed.is_empty() {
        return None;
    }
    match anthropic_web_url_kind(trimmed)? {
        AnthropicUrlKind::Website => Some(format!(
            "{trimmed} is an Anthropic website, so it can't be used as a plugin marketplace. To add the official marketplace, use the GitHub source {OFFICIAL_MARKETPLACE_REPO}."
        )),
        AnthropicUrlKind::OfficialRepo => Some(format!(
            "{trimmed} is the official marketplace's GitHub page, not a marketplace.json URL. To add the official marketplace, use the GitHub source {OFFICIAL_MARKETPLACE_REPO}."
        )),
    }
}

/// `refLint` (page.tsx:1297-1301): lints URLs in the URL field and http(s)
/// URLs pasted into the GitHub field; otherwise runs `lintMarketplaceRef`.
pub fn ref_lint(kind: Kind, reference: &str) -> Option<String> {
    match kind {
        Kind::Github => {
            let trimmed = js::trim(reference);
            let is_http = (trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://"))
                || (trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://"));
            if is_http && let Some(w) = lint_marketplace_url(reference) {
                return Some(w);
            }
            lint_marketplace_ref(reference, false)
        }
        Kind::Url => lint_marketplace_url(reference),
    }
}

/// `nameLint` (page.tsx:1142): `lintMarketplaceName(name, draftSource)`.
pub fn name_lint(name: &str, kind: Kind, reference: &str) -> Option<String> {
    claudius_core::plugins::lint_marketplace_name(name, &draft_source(kind, reference))
}

/// The add button's `disabled` (page.tsx:1224), negated; the form's
/// submit has the same guard (:1194).
pub fn can_add(name: &str, kind: Kind, reference: &str) -> bool {
    !js::trim(name).is_empty()
        && !js::trim(reference).is_empty()
        && ref_lint(kind, reference).is_none()
        && name_lint(name, kind, reference).is_none()
}

/// The line under the form (page.tsx:1242-1248): the last refusal, else
/// the ref lint.
pub fn ref_warning(error: Option<&str>, kind: Kind, reference: &str) -> Option<String> {
    error
        .map(str::to_owned)
        .or_else(|| ref_lint(kind, reference))
}

/// Whether the add-marketplace note shows (page.tsx:1255): once a source
/// is typed, and not while the form is replaced by the legacy line.
pub fn shows_trust_note(legacy_extra: bool, reference: &str) -> bool {
    !legacy_extra && !js::trim(reference).is_empty()
}

/// One structural change to a scope's marketplaces (usePlugins.ts:145-158).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// `{op: "add-extra", name, source}`: the name as typed (the server
    /// trims it), the source over the trimmed text.
    AddExtra { name: String, source: Value },
    /// `{op: "remove-extra", name}`.
    RemoveExtra { name: String },
    /// `{op: "remove-policy", list, index, expected}` (CC 2.1.330).
    RemovePolicy {
        list: Policy,
        index: usize,
        expected: SourceView,
    },
}

impl Op {
    /// The request's `op`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Op::AddExtra { .. } => "add-extra",
            Op::RemoveExtra { .. } => "remove-extra",
            Op::RemovePolicy { .. } => "remove-policy",
        }
    }

    /// Whose error line a refusal shows in.
    pub fn target(&self) -> Target {
        match self {
            Op::AddExtra { .. } => Target::Add,
            Op::RemoveExtra { .. } => Target::RemoveExtra,
            Op::RemovePolicy { list, .. } => Target::Policy(*list),
        }
    }
}

/// The component an answer goes back to: `ExtraList` (its add or one of
/// its removes) or one `PolicyList`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Add,
    RemoveExtra,
    Policy(Policy),
}
