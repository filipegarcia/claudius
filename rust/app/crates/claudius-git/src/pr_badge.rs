//! The header's PR / MR badge (`lib/shared/pr-badge.ts`, page.tsx:1635)
//! and base-divergence / PR-new-commits chips (`lib/shared/base-divergence.ts`,
//! CC 2.1.348).

use crate::types::{BaseDivergence, PrBadge, js_number};

/// `prBadgeLabel` (pr-badge.ts:109): `PR #123` / `MR !45`.
pub fn pr_badge_label(badge: &PrBadge) -> String {
    let github = badge.host == "github";
    let sigil = if github { "#" } else { "!" };
    let kind = if github { "PR" } else { "MR" };
    format!("{kind} {sigil}{}", js_number(badge.number))
}

/// The badge's `title` (page.tsx:1641): the label, ` — <title>` when it
/// has one, ` · <state>`, then ` · checks <checks>` unless `none`.
pub fn pr_badge_title(badge: &PrBadge) -> String {
    let mut t = pr_badge_label(badge);
    if let Some(title) = badge.title.as_deref().filter(|t| !t.is_empty()) {
        t.push_str(" — ");
        t.push_str(title);
    }
    t.push_str(" · ");
    t.push_str(&badge.state);
    if badge.checks != "none" {
        t.push_str(" · checks ");
        t.push_str(&badge.checks);
    }
    t
}

/// The badge's tone (page.tsx:1646): merged purple, closed red, draft
/// muted, anything else emerald.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Merged,
    Closed,
    Draft,
    Open,
}

pub fn pr_badge_tone(badge: &PrBadge) -> BadgeTone {
    match badge.state.as_str() {
        "merged" => BadgeTone::Merged,
        "closed" => BadgeTone::Closed,
        "draft" => BadgeTone::Draft,
        _ => BadgeTone::Open,
    }
}

/// The checks mark after the label: `✓` / `✗` / `•`, none for `none`.
pub fn pr_checks_mark(badge: &PrBadge) -> Option<&'static str> {
    match badge.checks.as_str() {
        "passing" => Some("✓"),
        "failing" => Some("✗"),
        "pending" => Some("•"),
        _ => None,
    }
}

/// `href={prBadge.url || undefined}`.
pub fn pr_badge_href(badge: &PrBadge) -> Option<&str> {
    (!badge.url.is_empty()).then_some(badge.url.as_str())
}

/// Chip text (`"↓3 behind main"`) and tooltip for `git-behind-base`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaseChip {
    pub text: String,
    pub title: String,
}

fn commits(n: f64) -> String {
    format!("{} commit{}", js_number(n), if n == 1. { "" } else { "s" })
}

/// `baseDivergenceLabel` (`lib/shared/base-divergence.ts:23`).
pub fn base_divergence_label(d: &BaseDivergence) -> BaseChip {
    let ahead = if d.ahead > 0. {
        format!(" It has {} the base doesn't.", commits(d.ahead))
    } else {
        String::new()
    };
    BaseChip {
        text: format!("↓{} behind {}", js_number(d.behind), d.base),
        title: format!(
            "This branch is {} behind {}, as of the last fetch.{} Merge or rebase onto {} to catch up.",
            commits(d.behind),
            d.base_ref,
            ahead,
            d.base,
        ),
    }
}

/// The behind-base chip, shown only when `behind > 0` (`page.tsx`, `943dad22`).
pub fn base_divergence_chip(d: &BaseDivergence) -> Option<BaseChip> {
    (d.behind > 0.).then(|| base_divergence_label(d))
}

/// Not TS (GF1050): the pull request couldn't be looked up. The branch may go
/// into another one than the default, so nothing is advised.
pub fn unknown_base_chip(default: Option<&BaseDivergence>) -> BaseChip {
    let mut title = "The pull request of this branch couldn't be looked up (offline, signed out or a limit reached), so the branch it goes into isn't known.".to_owned();
    if let Some(d) = default {
        title.push_str(&format!(
            " Compared with the default branch, it is {} behind {}, as of the last fetch.",
            commits(d.behind),
            d.base_ref,
        ));
    }
    BaseChip {
        text: "base unknown".into(),
        title,
    }
}

/// Tooltip for `git-pr-new-commits` (`app/[workspaceId]/git/page.tsx`, `943dad22`).
pub const PR_NEW_COMMITS_TITLE: &str = "The pull request has new commits this branch doesn't have yet. Fetch, then Pull to bring them in. (Also shown when this branch was rebased or rewritten locally and not pushed yet.)";
