//! `lib/shared/base-divergence.ts` (CC 2.1.348): how far the current branch
//! is behind its base, and whether its open PR has commits to pull. The
//! answer of [`crate::git::get_base_divergence`], written as the `base` of
//! `GET /api/workspaces/[id]/git/pr-status`, and the Git page's chip
//! wording ([`base_divergence_label`]).

use claudius_agent::js;
use serde_json::{Value, json};

use crate::js_num;

/// `BaseDivergence`.
#[derive(Clone, Debug, PartialEq)]
pub struct BaseDivergence {
    /// The base branch's name, e.g. `main`. Held as a JS string: a PR base
    /// from the CLI's JSON may carry a lone surrogate ([`crate::js_string`]).
    pub base: String,
    /// The ref the counts were taken against, e.g. `origin/main` (or the
    /// base's name when no ref was found and only the PR head counts).
    pub base_ref: String,
    /// Commits on the base that this branch doesn't have.
    pub behind: f64,
    /// Commits on this branch that the base doesn't have.
    pub ahead: f64,
    /// The PR's head has commits this branch doesn't.
    pub pr_has_new_commits: bool,
}

impl BaseDivergence {
    /// `{ base, baseRef, behind, ahead, prHasNewCommits }`. Write it with
    /// [`crate::js_string::stringify`].
    pub fn to_json(&self) -> Value {
        json!({
            "base": self.base,
            "baseRef": self.base_ref,
            "behind": js_num(self.behind),
            "ahead": js_num(self.ahead),
            "prHasNewCommits": self.pr_has_new_commits,
        })
    }
}

/// `commits(n)`: `1 commit`, `3 commits`.
fn commits(n: f64) -> String {
    let plural = if n == 1.0 { "" } else { "s" };
    format!("{} commit{plural}", js_number(n))
}

/// `${n}`: JS `Number::toString`.
fn js_number(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else {
        js::number_to_string(n)
    }
}

/// `baseDivergenceLabel`: the chip text (`↓3 behind main`) and its tooltip.
pub fn base_divergence_label(d: &BaseDivergence) -> (String, String) {
    let ahead = if d.ahead > 0.0 {
        format!(" It has {} the base doesn't.", commits(d.ahead))
    } else {
        String::new()
    };
    let text = format!("\u{2193}{} behind {}", js_number(d.behind), d.base);
    let title = format!(
        "This branch is {} behind {}, as of the last fetch.{ahead} Merge or rebase onto {} to catch up.",
        commits(d.behind),
        d.base_ref,
        d.base
    );
    (text, title)
}
