//! The current branch's PR / MR badge and the `origin` host behind
//! `workspaces/[id]/git/{pr-status,remote-host}` (D09): ports of
//! `lib/server/pr-status.ts`, `lib/shared/pr-badge.ts` and
//! `lib/shared/git-host.ts`.
//!
//! [`get_pr_status`] classifies `origin`'s URL ([`detect_git_remote_host`]),
//! reads the branch (`git rev-parse --abbrev-ref HEAD`, 2 s), and runs
//! `gh pr view <branch> --json …` (GitHub, [`GH_FIELDS`]: since CC 2.1.348
//! the PR's base branch and head commit too, for
//! [`crate::git::get_base_divergence`]) or `glab mr view <branch> -F json`
//! (GitLab) in the workspace's dir, 6 s and 1 MiB at most, with the
//! server's env plus `GH_PROMPT_DISABLED=1` / `GH_NO_UPDATE_NOTIFIER=1`
//! (gh) or `GLAB_CHECK_UPDATE=false` (glab). Any failure is no badge: a
//! missing CLI, a non-zero exit, a timeout, output that isn't JSON or a
//! shape without a number. Each answer, `null` too, is cached for 30 s per
//! `cwd|host|branch` (the clock read before the CLI ran), in this process,
//! with no eviction. As in TS, the branch reaches the CLI as given: one
//! named like an option (`-x`) reads as one.
//!
//! Not TS:
//! * only known good results count as passed (GF1048, [`normalize_github_pr`]);
//! * the badge is the branch's own or absent (GF1049, [`is_own`]): a branch
//!   that reads as a number isn't looked up, `GH_REPO` and `GITLAB_REPO` are
//!   taken out, and an answer for another branch or fork is dropped;
//! * a lookup that failed isn't "no pull request" (GF1050): the last answer
//!   for the branch stays, and without one [`Lookup::failed`] says so. A CLI
//!   that isn't installed is no failure, as before.
//!
//! The CLI's JSON is read like `JSON.parse`: a lone-surrogate escape stays a
//! lone surrogate ([`crate::js_string`]; write the badge with
//! [`crate::js_string::stringify`]), and a number past f64 is ±Infinity (a
//! number, written `null`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use claudius_agent::js;
use serde_json::{Map, Value, json};

use crate::db_agents::{as_str, number, number_json, with_infinities};
use crate::exec_file::{self, ErrorCode, ExecFileError, ExecFileOptions, ExecFileOutput};
use crate::git;
use crate::js_string::{self, NoPrimitive};

/// `CACHE_TTL_MS`.
const CACHE_TTL_MS: i64 = 30_000;
/// `EXEC_TIMEOUT_MS`: the `gh` / `glab` run.
const EXEC_TIMEOUT_MS: u64 = 6_000;
/// `currentBranch`'s timeout.
const BRANCH_TIMEOUT_MS: u64 = 2_000;
/// `gh pr view <branch> --json <fields>`: `baseRefName` and `headRefOid`
/// since CC 2.1.348. Not TS (GF1049): the head's branch and repository.
pub const GH_FIELDS: &str = "number,state,isDraft,statusCheckRollup,title,url,baseRefName,headRefOid,headRefName,headRepository,headRepositoryOwner,isCrossRepository";

// ------------------------------- git-host.ts -------------------------------

/// `GitRemoteHost`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitRemoteHost {
    Github,
    Gitlab,
    Other,
}

impl GitRemoteHost {
    pub fn as_str(self) -> &'static str {
        match self {
            GitRemoteHost::Github => "github",
            GitRemoteHost::Gitlab => "gitlab",
            GitRemoteHost::Other => "other",
        }
    }
}

/// The longest prefix of `s` without a `/` or `:` (`[^/:]+`, greedy).
fn host_run(s: &str) -> &str {
    &s[..s.find(['/', ':']).unwrap_or(s.len())]
}

/// `/^[a-z][a-z0-9+.-]*:\/\/(?:[^@/]*@)?([^/:]+)/`'s group: the userinfo
/// (up to the first `@`, if no `/` comes first) is skipped when a host
/// follows it, else the host starts right after `://`.
fn scheme_host(u: &str) -> Option<&str> {
    let mut chars = u.char_indices();
    if !matches!(chars.next(), Some((_, 'a'..='z'))) {
        return None;
    }
    let scheme_end = chars
        .find(|(_, c)| !matches!(c, 'a'..='z' | '0'..='9' | '+' | '.' | '-'))
        .map_or(u.len(), |(i, _)| i);
    let rest = u[scheme_end..].strip_prefix("://")?;
    if let Some(i) = rest.find(['@', '/'])
        && rest[i..].starts_with('@')
    {
        let host = host_run(&rest[i + 1..]);
        if !host.is_empty() {
            return Some(host);
        }
    }
    let host = host_run(rest);
    (!host.is_empty()).then_some(host)
}

/// `/^(?:[^@]*@)?([^/:]+):/`'s group: after the first `@` if a host and a
/// `:` follow it there, else from the start.
fn scp_host(u: &str) -> Option<&str> {
    fn followed_by_colon(s: &str) -> Option<&str> {
        let host = host_run(s);
        (!host.is_empty() && s[host.len()..].starts_with(':')).then_some(host)
    }
    if let Some(i) = u.find('@')
        && let Some(host) = followed_by_colon(&u[i + 1..])
    {
        return Some(host);
    }
    followed_by_colon(u)
}

/// `detectGitRemoteHost`: the lower-cased URL's host, from `scheme://[user@]
/// host…` or the scp-like `[user@]host:path`, is GitHub or GitLab when one
/// of its dot-separated labels is exactly `github` / `gitlab` (so
/// `github.com.attacker.net` is GitHub, `evil.com/github.com` isn't).
pub fn detect_git_remote_host(url: Option<&str>) -> GitRemoteHost {
    let Some(url) = url.filter(|u| !u.is_empty()) else {
        return GitRemoteHost::Other;
    };
    let u = url.to_lowercase();
    let host = scheme_host(&u).or_else(|| scp_host(&u)).unwrap_or("");
    let labels: Vec<&str> = host.split('.').collect();
    if labels.contains(&"github") {
        GitRemoteHost::Github
    } else if labels.contains(&"gitlab") {
        GitRemoteHost::Gitlab
    } else {
        GitRemoteHost::Other
    }
}

// ------------------------------- pr-badge.ts -------------------------------

/// `asRecord`: a non-array object.
fn as_record(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v?.as_object()
}

/// `String(v ?? "").toUpperCase()`; throws (`NoPrimitive`) for an object
/// with its own `toString`.
fn upper_string(v: Option<&Value>) -> Result<String, NoPrimitive> {
    Ok(match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js_string::to_upper(&js_string::to_js_string(v)?),
    })
}

/// The CLI's keys for the badge's `url` and (CC 2.1.348) `baseRefName` /
/// `headRefOid`.
struct Keys {
    url: &'static str,
    base: &'static str,
    head: &'static str,
}

/// `gh pr view --json …`'s.
const GITHUB_KEYS: Keys = Keys {
    url: "url",
    base: "baseRefName",
    head: "headRefOid",
};

/// `glab mr view -F json`'s.
const GITLAB_KEYS: Keys = Keys {
    url: "web_url",
    base: "target_branch",
    head: "sha",
};

/// `{ host, number, url, title?, state, checks, baseRefName?, headRefOid? }`:
/// the last two (CC 2.1.348) only for a non-empty string.
fn badge(
    host: &str,
    number: &Value,
    o: &Map<String, Value>,
    keys: &Keys,
    state: &str,
    checks: &str,
) -> Value {
    let mut b = Map::new();
    b.insert("host".into(), json!(host));
    b.insert("number".into(), number_json(number));
    let url = o.get(keys.url).and_then(as_str).unwrap_or("");
    b.insert("url".into(), json!(url));
    if let Some(title) = o.get("title").and_then(as_str) {
        b.insert("title".into(), json!(title));
    }
    b.insert("state".into(), json!(state));
    b.insert("checks".into(), json!(checks));
    let non_empty = |k: &str| o.get(k).and_then(as_str).filter(|s| !s.is_empty());
    if let Some(base) = non_empty(keys.base) {
        b.insert("baseRefName".into(), json!(base));
    }
    if let Some(head) = non_empty(keys.head) {
        b.insert("headRefOid".into(), json!(head));
    }
    Value::Object(b)
}

/// Whether the rollup's run `c` was followed by a re-run (GF1048): the same
/// check of the same workflow in the same Actions run, started after `c` had
/// ended. Another run may be for another event (a push beside a pull request)
/// and says nothing about `c`.
fn was_rerun(c: &Map<String, Value>, rollup: &[Value]) -> bool {
    let text = |c: &Map<String, Value>, k: &str| c.get(k).and_then(as_str).map(str::to_owned);
    let run = |c: &Map<String, Value>| {
        let url = text(c, "detailsUrl")?;
        let (_, rest) = url.split_once("/actions/runs/")?;
        let id = rest.split('/').next()?;
        (!id.is_empty()).then(|| id.to_owned())
    };
    let (Some(id), Some(name), Some(ended)) = (run(c), text(c, "name"), text(c, "completedAt"))
    else {
        return false;
    };
    // ISO times of one form, so they compare as text; `0001-…` is none.
    if ended.starts_with("0001") {
        return false;
    }
    rollup.iter().filter_map(Value::as_object).any(|o| {
        run(o).as_ref() == Some(&id)
            && text(o, "name").as_ref() == Some(&name)
            && text(o, "workflowName") == text(c, "workflowName")
            && text(o, "startedAt").is_some_and(|started| started > ended)
    })
}

/// `normalizeGithubPr`: `None` without a numeric `number`. The state is
/// `MERGED` / `CLOSED` (upper-cased), else `draft` for `isDraft: true`, else
/// `open`. The checks, not as in TS (GF1048), whose list of bad results
/// leaves some out: SUCCESS passes, NEUTRAL and SKIPPED don't count, the
/// known bad results fail, and anything else is still pending. A run that was
/// followed by a re-run of itself doesn't count ([`was_rerun`]). One failing
/// run makes them `failing`; else a pending one `pending`; else a passed one
/// `passing`; else `none`. Each field is read as `String(…)`, which throws
/// for an object with its own `toString` (no badge). A non-empty string
/// `baseRefName` / `headRefOid` is carried over (CC 2.1.348).
pub fn normalize_github_pr(raw: &Value) -> Result<Option<Value>, NoPrimitive> {
    let Some(o) = as_record(Some(raw)) else {
        return Ok(None);
    };
    let Some(n) = o.get("number").filter(|v| number(v).is_some()) else {
        return Ok(None);
    };
    let gh_state = o
        .get("state")
        .and_then(as_str)
        .map(js_string::to_upper)
        .unwrap_or_default();
    let state = match gh_state.as_str() {
        "MERGED" => "merged",
        "CLOSED" => "closed",
        _ if o.get("isDraft") == Some(&Value::Bool(true)) => "draft",
        _ => "open",
    };
    let rollup = match o.get("statusCheckRollup") {
        Some(Value::Array(a)) => a.as_slice(),
        _ => &[],
    };
    let (mut failing, mut any_pending, mut any_passing) = (false, false, false);
    for c in rollup {
        let Some(cr) = as_record(Some(c)) else {
            continue;
        };
        let status = upper_string(cr.get("status"))?;
        let conclusion = upper_string(cr.get("conclusion"))?;
        let legacy = upper_string(cr.get("state"))?;
        if was_rerun(cr, rollup) {
            continue;
        }
        // A check run has a conclusion once it is complete, a commit status
        // a state.
        let result = [&conclusion, &legacy, &status]
            .into_iter()
            .find(|r| !r.is_empty())
            .map_or("", String::as_str);
        match result {
            // Not over yet, whatever it says so far.
            "SUCCESS" if !matches!(status.as_str(), "" | "COMPLETED") => any_pending = true,
            "SUCCESS" => any_passing = true,
            "" | "NEUTRAL" | "SKIPPED" => {}
            "FAILURE" | "FAILED" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED"
            | "STARTUP_FAILURE" => {
                failing = true;
                break;
            }
            _ => any_pending = true,
        }
    }
    let checks = if failing {
        "failing"
    } else if any_pending {
        "pending"
    } else if any_passing {
        "passing"
    } else {
        "none"
    };
    Ok(Some(badge("github", n, o, &GITHUB_KEYS, state, checks)))
}

/// `normalizeGitlabMr`: `None` without a numeric `iid`. The state is
/// `merged` / `closed` (lower-cased), else `draft` for `draft: true` or
/// `work_in_progress: true`, else `open`. The checks come from `pipeline`
/// (or, when that isn't an object, `head_pipeline`) `status`: `success`,
/// `failed` (not TS, GF1048: `canceled` too), one of the waiting states
/// (`pending`; not TS: `manual`, `canceling` and `waiting_for_callback` too),
/// else `none`. A non-empty
/// string `target_branch` / `sha` is the `baseRefName` / `headRefOid` (CC
/// 2.1.348).
pub fn normalize_gitlab_mr(raw: &Value) -> Option<Value> {
    let o = as_record(Some(raw))?;
    let iid = o.get("iid").filter(|v| number(v).is_some())?;
    let gl_state = o
        .get("state")
        .and_then(as_str)
        .map(str::to_lowercase)
        .unwrap_or_default();
    let is_true = |k: &str| o.get(k) == Some(&Value::Bool(true));
    let state = match gl_state.as_str() {
        "merged" => "merged",
        "closed" => "closed",
        _ if is_true("draft") || is_true("work_in_progress") => "draft",
        _ => "open",
    };
    let pipeline = as_record(o.get("pipeline")).or_else(|| as_record(o.get("head_pipeline")));
    let pstatus = pipeline
        .and_then(|p| p.get("status"))
        .and_then(as_str)
        .map(str::to_lowercase)
        .unwrap_or_default();
    let checks = match pstatus.as_str() {
        "success" => "passing",
        "failed" | "canceled" => "failing",
        "running"
        | "pending"
        | "created"
        | "preparing"
        | "scheduled"
        | "waiting_for_resource"
        | "waiting_for_callback"
        | "canceling"
        | "manual" => "pending",
        _ => "none",
    };
    Some(badge("gitlab", iid, o, &GITLAB_KEYS, state, checks))
}

/// `normalize…(JSON.parse(stdout))` inside `getPrStatus`'s `try`: any throw
/// (not JSON, a field `String()` can't print) is no badge. `host` is GitHub
/// or GitLab.
pub fn badge_from_stdout(host: GitRemoteHost, stdout: &str) -> Option<Value> {
    badge_of(host, &parse_stdout(stdout)?)
}

fn parse_stdout(stdout: &str) -> Option<Value> {
    if js::json_parse_error(stdout).is_some() {
        return None;
    }
    js_string::parse(&with_infinities(stdout)).ok()
}

fn badge_of(host: GitRemoteHost, raw: &Value) -> Option<Value> {
    match host {
        GitRemoteHost::Github => normalize_github_pr(raw).ok().flatten(),
        _ => normalize_gitlab_mr(raw),
    }
}

// ------------------------- whose pull request (GF1049) -------------------------

/// Where the current branch's own pull request comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Head {
    pub branch: String,
    /// The remote branch it tracks (`branch.<name>.merge`).
    pub upstream: Option<String>,
    /// `owner/repo` of the remote it is pushed to.
    pub repo: Option<String>,
    /// There are other remotes, so the CLI may have asked another repository.
    pub other_remotes: bool,
}

impl Head {
    async fn read(cwd: &str, branch: &str) -> Head {
        let config = git::PushConfig::read(cwd).await;
        let remote = config.push_remote(branch).unwrap_or("origin");
        Head {
            branch: branch.to_owned(),
            upstream: config
                .get(&format!("branch.{branch}.merge"))
                .and_then(|m| m.strip_prefix("refs/heads/"))
                .map(str::to_owned),
            repo: config
                .get(&format!("remote.{remote}.url"))
                .and_then(repo_path),
            other_remotes: config.remotes().len() > 1,
        }
    }
}

/// The path of a repository's address, lower-cased and without `.git`
/// (`owner/repo`, on GitLab maybe `group/sub/repo`).
fn repo_path(url: &str) -> Option<String> {
    let rest = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?.1,
        None => url.split_once(':')?.1,
    };
    let path = rest.trim_matches('/').to_lowercase();
    let path = path.strip_suffix(".git").unwrap_or(&path);
    path.contains('/').then(|| path.to_owned())
}

/// Whether the CLI's answer `raw` is `head`'s own pull request, and not one
/// of another branch, fork or repository. A field the answer doesn't have
/// says nothing.
pub fn is_own(host: GitRemoteHost, raw: &Value, head: &Head) -> bool {
    let Some(o) = raw.as_object() else {
        return true;
    };
    let github = host == GitRemoteHost::Github;
    let text = |k: &str| o.get(k).and_then(as_str).filter(|s| !s.is_empty());
    let (source, base) = if github {
        (text("headRefName"), text("baseRefName"))
    } else {
        (text("source_branch"), text("target_branch"))
    };
    if source.is_some_and(|s| s != head.branch) {
        return false;
    }
    // Under another name on the remote: the one found is then another branch
    // that is called as this one is here. Not for a branch that was made from
    // the pull request's base and still tracks that.
    if let (Some(up), Some(base)) = (head.upstream.as_deref(), base)
        && up != head.branch
        && up != base
    {
        return false;
    }
    let mine = head.repo.as_deref();
    if github {
        let owner = o
            .get("headRepositoryOwner")
            .and_then(|v| v.get("login"))
            .and_then(as_str)
            .map(str::to_lowercase);
        let my_owner = mine.and_then(|r| r.split('/').next());
        let (Some(owner), Some(my_owner)) = (owner, my_owner) else {
            return true;
        };
        // With one remote only a fork has another owner than its address
        // says, or the repository has moved.
        let fork = o.get("isCrossRepository") == Some(&Value::Bool(true));
        return owner == my_owner || !(fork || head.other_remotes);
    }
    let project = |k: &str| o.get(k).and_then(Value::as_i64);
    if let (Some(from), Some(to)) = (project("source_project_id"), project("target_project_id"))
        && from != to
    {
        return false;
    }
    let asked = text("web_url")
        .and_then(|u| u.split("/-/").next())
        .and_then(repo_path);
    match (asked, mine) {
        (Some(asked), Some(mine)) => asked == mine || !head.other_remotes,
        _ => true,
    }
}

/// `123`, `#123` or `!123`: `gh` and `glab` read it as a number, not a branch.
fn reads_as_number(branch: &str) -> bool {
    let digits = branch.trim_start_matches(['#', '!']);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// `-x`: `gh` and `glab` read it as an option. git makes no such branch.
fn reads_as_option(branch: &str) -> bool {
    branch.starts_with('-')
}

// ------------------------------- pr-status.ts -------------------------------

struct Hit {
    at: i64,
    found: Lookup,
}

/// What a lookup says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lookup {
    pub badge: Option<Value>,
    /// The CLI couldn't say, and never could for this branch: whether it has
    /// a pull request, and into what, isn't known (GF1050).
    pub failed: bool,
}

/// Whether the CLI's error only says that there is nothing to show: no pull
/// request, or no repository on a host it knows.
fn says_none(stderr: &str) -> bool {
    let e = stderr.to_lowercase();
    [
        "no pull requests found",
        "no open merge request",
        "no merge request",
        "none of the git remotes",
    ]
    .iter()
    .any(|t| e.contains(t))
}

/// The module's `cache`: `${cwd}|${host}|${branch}` → the answer and when
/// its run started.
static CACHE: LazyLock<Mutex<HashMap<String, Hit>>> = LazyLock::new(Default::default);

/// `currentBranch`: `git rev-parse --abbrev-ref HEAD` in `cwd` (2 s), JS-
/// trimmed; `None` when that fails, is blank, or reads `HEAD` (detached).
/// `Err` when git was stopped before it could say.
async fn current_branch(cwd: &str) -> Result<Option<String>, ()> {
    let opts = ExecFileOptions {
        cwd: Some(Path::new(cwd)),
        timeout_ms: BRANCH_TIMEOUT_MS,
        ..ExecFileOptions::default()
    };
    branch_of(exec_file::exec_file("git", &["rev-parse", "--abbrev-ref", "HEAD"], opts).await)
}

fn branch_of(run: Result<ExecFileOutput, ExecFileError>) -> Result<Option<String>, ()> {
    match run {
        Ok(out) => {
            let branch = js::trim(&out.stdout);
            Ok((!branch.is_empty() && branch != "HEAD").then(|| branch.to_owned()))
        }
        Err(e) if e.code == ErrorCode::Null => Err(()),
        Err(_) => Ok(None),
    }
}

/// What a failed lookup leaves: the last answer for the branch, if any.
fn after_failure(before: Option<Lookup>) -> Lookup {
    before.unwrap_or(Lookup {
        badge: None,
        failed: true,
    })
}

/// `getPrStatus(cwd)`: the badge as `JSON.stringify` writes it (through
/// [`js_string::stringify`]), or `None`.
pub async fn get_pr_status(cwd: &str) -> Option<Value> {
    look_up(cwd).await.badge
}

/// [`get_pr_status`], and whether the lookup failed.
pub async fn look_up(cwd: &str) -> Lookup {
    let Ok(url) = git::origin_remote_url(cwd).await else {
        return after_failure(None);
    };
    let host = detect_git_remote_host(url.as_deref());
    if host == GitRemoteHost::Other {
        return Lookup::default();
    }
    let branch = match current_branch(cwd).await {
        Ok(Some(branch)) => branch,
        Ok(None) => return Lookup::default(),
        Err(()) => return after_failure(None),
    };
    if reads_as_number(&branch) || reads_as_option(&branch) {
        return Lookup::default();
    }
    let key = format!("{cwd}|{}|{branch}", host.as_str());
    let now = crate::now_ms();
    let before = {
        let cache = CACHE.lock().unwrap();
        match cache.get(&key) {
            Some(hit) if now - hit.at < CACHE_TTL_MS => return hit.found.clone(),
            Some(hit) => Some(hit.found.clone()),
            None => None,
        }
    };
    let opts = ExecFileOptions {
        cwd: Some(Path::new(cwd)),
        timeout_ms: EXEC_TIMEOUT_MS,
        ..ExecFileOptions::default()
    };
    // The two that point every workspace at one repository, and the two that
    // colour the JSON.
    let removed = ["GH_REPO", "GITLAB_REPO", "CLICOLOR_FORCE", "GH_FORCE_TTY"];
    let run = if host == GitRemoteHost::Github {
        exec_file::exec_file_env(
            "gh",
            &["pr", "view", &branch, "--json", GH_FIELDS],
            opts,
            &[("GH_PROMPT_DISABLED", "1"), ("GH_NO_UPDATE_NOTIFIER", "1")],
            &removed,
        )
        .await
    } else {
        exec_file::exec_file_env(
            "glab",
            &["mr", "view", &branch, "-F", "json"],
            opts,
            &[("GLAB_CHECK_UPDATE", "false")],
            &removed,
        )
        .await
    };
    let answer = match run {
        Ok(out) => parse_stdout(&out.stdout).ok_or(()),
        Err(e) if e.code == ErrorCode::Name("ENOENT".into()) || says_none(&e.stderr) => {
            Ok(Value::Null)
        }
        Err(_) => Err(()),
    };
    let found = match answer {
        Ok(raw) => {
            let mut badge = badge_of(host, &raw);
            if badge.is_some() && !is_own(host, &raw, &Head::read(cwd, &branch).await) {
                badge = None;
            }
            Lookup {
                badge,
                failed: false,
            }
        }
        Err(()) => after_failure(before),
    };
    CACHE.lock().unwrap().insert(
        key,
        Hit {
            at: now,
            found: found.clone(),
        },
    );
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_by_label() {
        let h = |u: &str| detect_git_remote_host(Some(u)).as_str();
        assert_eq!(h("https://github.com/o/r.git"), "github");
        assert_eq!(h("git@gitlab.com:o/r.git"), "gitlab");
        assert_eq!(h("ssh://git@GitHub.com/o/r"), "github");
        assert_eq!(h("https://evil.com/github.com"), "other");
        assert_eq!(h("https://u@/github"), "other");
        assert_eq!(h("@:x"), "other");
        assert_eq!(detect_git_remote_host(None).as_str(), "other");
    }

    fn checks(runs: Value) -> String {
        let raw = json!({"number": 1, "statusCheckRollup": runs});
        normalize_github_pr(&raw).unwrap().unwrap()["checks"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// GF1048: each result beside a success.
    #[test]
    fn only_good_results_pass() {
        let ok = json!({"status": "COMPLETED", "conclusion": "SUCCESS"});
        let done = |c: &str| json!({"status": "COMPLETED", "conclusion": c});
        let state = |s: &str| json!({"state": s});
        let waits = |s: &str| json!({"status": s, "conclusion": ""});
        for (run, want) in [
            (done("SUCCESS"), "passing"),
            (done("NEUTRAL"), "passing"),
            (done("SKIPPED"), "passing"),
            (done("FAILURE"), "failing"),
            (done("CANCELLED"), "failing"),
            (done("TIMED_OUT"), "failing"),
            (done("STARTUP_FAILURE"), "failing"),
            (done("ACTION_REQUIRED"), "failing"),
            (done("STALE"), "pending"),
            (done("SOMETHING_NEW"), "pending"),
            (waits("WAITING"), "pending"),
            (waits("REQUESTED"), "pending"),
            (waits("IN_PROGRESS"), "pending"),
            (state("SUCCESS"), "passing"),
            (state("ERROR"), "failing"),
            (state("FAILURE"), "failing"),
            (state("EXPECTED"), "pending"),
        ] {
            for runs in [json!([run, ok]), json!([ok, run])] {
                assert_eq!(checks(runs.clone()), want, "{runs}");
            }
        }
        assert_eq!(checks(json!([done("SKIPPED")])), "none");
        assert_eq!(checks(json!([])), "none");
    }

    /// GF1048: a re-run stands for the run it repeats, and for no other.
    #[test]
    fn a_rerun_replaces_only_its_own_run() {
        let run = |id: u32, job: u32, c: &str, start: &str, end: &str| {
            json!({
                "name": "test", "workflowName": "CI", "status": "COMPLETED", "conclusion": c,
                "startedAt": start, "completedAt": end,
                "detailsUrl": format!("https://github.com/o/r/actions/runs/{id}/job/{job}"),
            })
        };
        let (t1, t2) = ("2026-12-31T10:00:00Z", "2026-12-31T10:05:00Z");
        let (t3, t4) = ("2026-12-31T11:00:00Z", "2026-12-31T11:05:00Z");
        let failed = run(7, 1, "FAILURE", t1, t2);
        assert_eq!(
            checks(json!([failed, run(7, 2, "SUCCESS", t3, t4)])),
            "passing"
        );
        // Another run of the workflow (a push beside a pull request), and a
        // job of the same name that ran beside it.
        assert_eq!(
            checks(json!([failed, run(8, 2, "SUCCESS", t3, t4)])),
            "failing"
        );
        assert_eq!(
            checks(json!([failed, run(7, 2, "SUCCESS", t1, t4)])),
            "failing"
        );
        // The re-run failed after a success.
        assert_eq!(
            checks(json!([
                run(7, 1, "SUCCESS", t1, t2),
                run(7, 2, "FAILURE", t3, t4)
            ])),
            "failing"
        );
    }

    /// GF1050: git that was stopped hasn't said there is no branch.
    #[test]
    fn a_stopped_git_is_a_failed_lookup() {
        let failed = |code| {
            branch_of(Err(ExecFileError {
                message: String::new(),
                code,
                stdout: String::new(),
                stderr: String::new(),
            }))
        };
        assert_eq!(failed(ErrorCode::Null), Err(()));
        assert_eq!(failed(ErrorCode::Exit(128)), Ok(None));
        assert_eq!(failed(ErrorCode::Name("ENOENT".into())), Ok(None));
    }

    /// GF1049: the branch's own pull request, or none.
    #[test]
    fn another_branchs_or_forks_pull_request_is_not_ours() {
        let head = |branch: &str, upstream: &str, other_remotes: bool| Head {
            branch: branch.into(),
            upstream: Some(upstream.into()),
            repo: Some("me/proj".into()),
            other_remotes,
        };
        let gh = |branch: &str, owner: &str, fork: bool| {
            json!({
                "number": 1, "headRefName": branch, "baseRefName": "main",
                "headRepositoryOwner": {"login": owner}, "isCrossRepository": fork,
            })
        };
        let own = |raw: Value, h: &Head| is_own(GitRemoteHost::Github, &raw, h);
        let fix = head("fix", "fix", false);
        assert!(own(gh("fix", "Me", false), &fix));
        // The repository has moved to another owner.
        assert!(own(gh("fix", "us", false), &fix));
        assert!(!own(gh("other", "me", false), &fix));
        assert!(!own(gh("fix", "stranger", true), &fix));
        // The `upstream` remote's own branch of the same name.
        assert!(!own(gh("fix", "them", false), &head("fix", "fix", true)));
        assert!(own(gh("fix", "me", true), &head("fix", "fix", true)));
        // Made from `origin/main`, or called otherwise on the remote.
        assert!(own(gh("fix", "me", false), &head("fix", "main", false)));
        assert!(!own(
            gh("fix", "me", false),
            &head("fix", "feature-x", false)
        ));

        let gl = |from: i64, project: &str| {
            json!({
                "iid": 1, "source_branch": "fix", "target_branch": "main",
                "source_project_id": from, "target_project_id": 5,
                "web_url": format!("https://gitlab.com/{project}/-/merge_requests/1"),
            })
        };
        let own = |raw: Value, h: &Head| is_own(GitRemoteHost::Gitlab, &raw, h);
        assert!(own(gl(5, "me/proj"), &fix));
        assert!(!own(gl(9, "me/proj"), &fix));
        assert!(!own(gl(5, "them/proj"), &head("fix", "fix", true)));

        for b in ["123", "#123", "!123"] {
            assert!(reads_as_number(b), "{b}");
        }
        assert!(!reads_as_number("fix-123"));
        assert!(reads_as_option("--x") && reads_as_option("-"));
        assert!(!reads_as_option("fix-1"));
        assert_eq!(
            repo_path("git@github.com:Me/Proj.git").as_deref(),
            Some("me/proj")
        );
        assert_eq!(
            repo_path("https://u@github.com/me/proj/").as_deref(),
            Some("me/proj")
        );
    }

    /// GF1050: a failure keeps what was known, also that there is none.
    #[test]
    fn a_failed_lookup_is_not_an_answer() {
        let known = Lookup {
            badge: Some(json!({"number": 1, "baseRefName": "release"})),
            failed: false,
        };
        assert_eq!(after_failure(Some(known.clone())), known);
        assert_eq!(after_failure(Some(Lookup::default())), Lookup::default());
        assert!(after_failure(None).failed);
        assert!(says_none("no pull requests found for branch \"x\""));
        assert!(!says_none("HTTP 403: API rate limit exceeded"));
    }

    #[test]
    fn scheme_and_scp_groups() {
        assert_eq!(scheme_host("https://a@b@c/x"), Some("b@c"));
        assert_eq!(scheme_host("https://user@/x"), Some("user@"));
        assert_eq!(scheme_host("https:///x"), None);
        assert_eq!(scheme_host("1https://x"), None);
        assert_eq!(scp_host("a:b@c:d"), Some("c"));
        assert_eq!(scp_host("user@host/path:x"), None);
        assert_eq!(scp_host("@:x"), Some("@"));
        assert_eq!(scp_host("c:/x"), Some("c"));
    }
}
